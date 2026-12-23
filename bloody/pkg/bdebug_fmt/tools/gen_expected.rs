//! Writes `expected_tests.blood`: for every Unicode scalar value, what Rust says about it,
//! compressed into ranges. `exhaustive_tests.blood` walks all scalar values and compares the
//! Blood port against these ranges.
//!
//! The values come from the Rust standard library itself, not from the tables in
//! `tables.blood`, so the check is independent of the port. Some predicates are unstable or
//! private in Rust 1.99.1, so the program needs `RUSTC_BOOTSTRAP=1` (it still compiles with the
//! stable toolchain and its library):
//!
//! - `is_private_use`, `is_assigned`: feature `char_unassigned_private_use`.
//! - `is_default_ignorable`: feature `default_ignorable`.
//! - `is_format_control`, `is_grapheme_extender` are private `char` methods; the program calls
//!   the table lookups they wrap (`core::unicode::unicode_data::{cf, grapheme_extend}`, feature
//!   `unicode_internals`) behind the same guards as `char/methods.rs`.
//!
//! Usage (from `bloody/pkg/bdebug_fmt`):
//!
//! ```sh
//! RUSTC_BOOTSTRAP=1 rustc --edition 2021 -O -o /tmp/gen_expected tools/gen_expected.rs
//! /tmp/gen_expected > expected_tests.blood
//! ```
//!
//! The program also checks the assumption the Blood test relies on: every char's
//! `escape_debug` output is the char itself, `\u{<lowercase hex>}`, or one of the backslash
//! escapes, and `{:?}` of a char and of a one-char string add only the quotes and the quote
//! escapes to it.

#![feature(char_unassigned_private_use, default_ignorable, unicode_internals)]
#![allow(internal_features)]

extern crate core;

use core::unicode::unicode_data::{cf, grapheme_extend};
use std::fmt::Write as _;

fn is_format_control(c: char) -> bool {
    c > '\u{AC}' && cf::lookup(c)
}

fn is_grapheme_extender(c: char) -> bool {
    c > '\u{02FF}' && grapheme_extend::lookup(c)
}

/// The backslash escape of the chars `escape_debug_ext` special-cases (with both quote
/// switches on).
fn backslash(c: char) -> Option<&'static str> {
    Some(match c {
        '"' => "\\\"",
        '\'' => "\\'",
        '\\' => "\\\\",
        '\n' => "\\n",
        '\t' => "\\t",
        '\r' => "\\r",
        '\0' => "\\0",
        _ => return None,
    })
}

/// Classifies an `escape_debug` output: `true` for `\u{..}`, `false` for the char itself or
/// its backslash escape. Panics on anything else.
fn is_unicode_escape(c: char, out: &str) -> bool {
    if out == format!("\\u{{{:x}}}", c as u32) {
        return true;
    }
    let plain = c.to_string();
    let expected = backslash(c).unwrap_or(&plain);
    assert_eq!(out, expected, "U+{:04X}: unexpected escape_debug output", c as u32);
    false
}

/// The escaped form the Blood test builds: backslash escape, `\u{..}` or the char.
fn form(c: char, unicode: bool, single: bool, double: bool) -> String {
    match c {
        '"' if !double => "\"".to_string(),
        '\'' if !single => "'".to_string(),
        _ => match backslash(c) {
            Some(b) => b.to_string(),
            None if unicode => format!("\\u{{{:x}}}", c as u32),
            None => c.to_string(),
        },
    }
}

/// Inclusive ranges of the scalar values where `f` holds, flattened `[lo, hi, lo, hi, ...]`.
fn ranges(f: impl Fn(char) -> bool) -> Vec<u32> {
    let mut out = Vec::new();
    let mut open: Option<u32> = None;
    for u in 0..=0x11_0000u32 {
        let hit = char::from_u32(u).is_some_and(&f);
        match (open, hit) {
            (None, true) => open = Some(u),
            (Some(lo), false) => {
                out.push(lo);
                out.push(u - 1);
                open = None;
            }
            _ => {}
        }
    }
    out
}

fn main() {
    let version = std::process::Command::new(std::env::var("RUSTC").unwrap_or("rustc".into()))
        .arg("--version")
        .output()
        .map(|o| String::from_utf8(o.stdout).unwrap().trim().to_string())
        .expect("run rustc --version");

    for u in 0..=0x10_FFFFu32 {
        let Some(c) = char::from_u32(u) else { continue };
        let all = is_unicode_escape(c, &c.escape_debug().to_string());
        let after = format!("a{c}").escape_debug().to_string();
        let cont = is_unicode_escape(c, after.strip_prefix('a').unwrap());
        assert_eq!(format!("{c:?}"), format!("'{}'", form(c, all, true, false)));
        assert_eq!(format!("{:?}", c.to_string()), format!("\"{}\"", form(c, all, false, true)));
        assert!(all || !cont, "U+{u:04X}: escaped after the first char only");
        assert_eq!(all && !cont, all && is_grapheme_extender(c) && !matches!(u, 0xFF9E | 0xFF9F) && {
            // Escaped at the start only because of the grapheme extender switch.
            !(c.is_control()
                || c.is_private_use()
                || c.is_whitespace()
                || c.is_default_ignorable()
                || is_format_control(c)
                || !c.is_assigned())
        });
    }

    let props: [(&str, &str, Box<dyn Fn(char) -> bool>); 9] = [
        ("WHITESPACE", "`char::is_whitespace`", Box::new(|c: char| c.is_whitespace())),
        ("CONTROL", "`char::is_control`", Box::new(|c: char| c.is_control())),
        ("PRIVATE_USE", "`char::is_private_use`", Box::new(|c: char| c.is_private_use())),
        ("FORMAT_CONTROL", "`char::is_format_control`", Box::new(is_format_control)),
        ("ASSIGNED", "`char::is_assigned`", Box::new(|c: char| c.is_assigned())),
        ("DEFAULT_IGNORABLE", "`char::is_default_ignorable`", Box::new(|c: char| c.is_default_ignorable())),
        ("GRAPHEME_EXTENDER", "`char::is_grapheme_extender`", Box::new(is_grapheme_extender)),
        (
            "UNICODE_ESCAPE",
            "`c.escape_debug()` is `\\u{..}`",
            Box::new(|c: char| is_unicode_escape(c, &c.escape_debug().to_string())),
        ),
        (
            "UNICODE_ESCAPE_AFTER_FIRST",
            "`c` escapes as `\\u{..}` in `s.escape_debug()` past the first char",
            Box::new(|c: char| {
                let s = format!("a{c}").escape_debug().to_string();
                is_unicode_escape(c, s.strip_prefix('a').unwrap())
            }),
        ),
    ];

    let mut out = String::new();
    writeln!(out, "// Generated by tools/gen_expected.rs with {version}. Do not edit.").unwrap();
    writeln!(out, "namespace rsfmt").unwrap();
    for (name, what, f) in props {
        let r = ranges(f);
        writeln!(out).unwrap();
        writeln!(out, "/// The scalar values where {what} holds: inclusive ranges, `[lo, hi, ...]`.").unwrap();
        writeln!(out, "priv const EXPECTED_{name}: [u32; {}] = [", r.len()).unwrap();
        for chunk in r.chunks(16) {
            let line: Vec<String> = chunk.iter().map(|u| format!("{u:#x}")).collect();
            writeln!(out, "    {},", line.join(", ")).unwrap();
        }
        writeln!(out, "]").unwrap();
    }
    print!("{out}");
}
