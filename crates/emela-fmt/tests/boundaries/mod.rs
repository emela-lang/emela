use super::{FormatError, check, format, normalized_tokens, parse};
use emela_syntax::SyntaxKind;

#[test]
fn errors_report_the_count_or_the_internal_cause() {
    for (src, count) in [("fn f()", "1 error"), ("fn f()\nfn g()", "2 errors")] {
        assert_eq!(
            format(src).unwrap_err().to_string(),
            format!("cannot format a file with syntax errors ({count})")
        );
    }
    let cause = FormatError::Internal("the output changed the tokens".into());
    assert_eq!(
        cause.to_string(),
        "internal formatter error: the output changed the tokens"
    );
}

fn tokens(src: &str) -> Vec<String> {
    normalized_tokens(&parse(src).syntax())
        .into_iter()
        .filter(|(kind, _)| *kind != SyntaxKind::LAMBDA_EXPR)
        .map(|(_, text)| text)
        .collect()
}

/// Pin the comparison to the intended tokens. If normalizing loses part
/// of both files, a before/after comparison alone cannot tell.
#[test]
fn normalization_keeps_parameter_separators_and_the_body() {
    let expected = [
        "fn", "add", "(", ")", "{", "|", "a", ",", "b", "|", "a", "+", "b", "}",
    ];
    for src in [
        "fn add() { fn(a, b,) { a + b } }",
        "fn add() { |a, b| a + b }",
    ] {
        assert_eq!(tokens(src), expected);
        assert_eq!(check("lambda", src, 80), "fn add() { |a, b| a + b }\n");
    }
}

/// `[fmt.wrap]` aligns the keyword with the broken pipes, at the nesting
/// depth of the pipeline itself.
#[test]
fn broken_pipeline_in_an_if_arm() {
    let src = "fn f() {\n  if ready {\n    items\n      |> first() match { _ -> 0 }\n  }\n}\n";
    assert_eq!(
        check("pipeline", src, 80),
        "fn f() {\n  if ready {\n    items\n      |> first()\n      match { _ -> 0 }\n  }\n}\n"
    );
}

#[test]
fn payloads_on_their_own_do_not_break_an_inline_enum() {
    let expected = "enum Shape { Circle(Int), Square(width: Int) }\n";
    assert_eq!(check("payload", expected, 80), expected);
}

/// Grouping the items of a with can change, the presence and order of
/// the items and their arguments cannot.
#[test]
fn with_normalization_keeps_the_header_and_the_argument_lists() {
    let expected = [
        "fn", "f", "(", ")", "{", "with", "Db", "(", "1", ")", ",", "Log", "{", "run", "(", ")",
        "}", "}",
    ];
    for src in [
        "fn f() { with (Db(1), Log,) { run() } }",
        "fn f() { with Db(1), Log { run() } }",
    ] {
        assert_eq!(tokens(src), expected);
    }
}

#[test]
fn empty_parameter_lists_have_one_opening_and_one_closing_pipe() {
    for src in [
        "fn f() { | | 1 }",
        "fn f() { || 1 }",
        "fn f() { fn() { 1 } }",
    ] {
        assert_eq!(check("empty", src, 80), "fn f() { || 1 }\n");
    }
}

/// The first line of a call can fit exactly, although the lambda needs
/// multiple lines. One column less breaks the argument list (`[fmt.wrap]`).
#[test]
fn a_hugged_lambda_can_fill_the_last_column() {
    let src = "fn f() {\n  run(x, |y| {\n    g(y)\n  })\n}\n";
    let width = "  run(x, |y| {".len();
    assert_eq!(check("exact", src, width), src);
    assert_eq!(
        check("short", src, width - 1),
        "fn f() {\n  run(\n    x,\n    |y| {\n      g(y)\n    },\n  )\n}\n"
    );
}

/// The body of the first arm sets the limit on padding (`[fmt.block]`).
#[test]
fn aligning_arms_can_use_the_last_column() {
    let src = "fn f() {\n  x match {\n    Long -> 0\n    _    -> 1234\n  }\n}\n";
    let width = "    _    -> 1234".len();
    assert_eq!(check("exact", src, width), src);
    assert_eq!(
        check("short", src, width - 1),
        src.replace("_    ->", "_ ->")
    );
}

#[test]
fn interpolation_stays_unbroken_even_when_the_call_exceeds_the_width() {
    let src = "fn f() {\n  \"#{function(one, two, three)}\"\n}\n";
    assert_eq!(check("interpolation", src, 12), src);
}

/// The surrounding parentheses in an arithmetic expression carry meaning.
/// In particular, they cannot be dropped as they may for a chain of `||`.
#[test]
fn normalization_preserves_arithmetic_grouping() {
    let src = "fn f() { (a + b) * c }";
    assert_eq!(
        tokens(src),
        [
            "fn", "f", "(", ")", "{", "(", "a", "+", "b", ")", "*", "c", "}"
        ]
    );
    assert_ne!(tokens(src), tokens("fn f() { a + b * c }"));
}

/// A body with only a binding still needs braces. It can stay on one
/// line if the whole call fits.
#[test]
fn single_line_call_with_a_block_lambda() {
    let src = "fn f() {\n  run(x, |y| { z = y })\n}\n";
    assert_eq!(check("binding", src, "  run(x, |y| { z = y })".len()), src);
}

#[test]
fn pipe_stays_with_the_start_of_a_multiline_lambda_if_it_fits() {
    let src = "fn f() {\n  xs |> map(|x| {\n    g(x)\n  })\n}\n";
    let width = "  xs |> map(|x| {".len();
    assert_eq!(check("pipe", src, width), src);
    assert_eq!(
        check("pipe", src, width - 1),
        "fn f() {\n  xs\n    |> map(|x| {\n      g(x)\n    })\n}\n"
    );
}

/// Only the final CR belongs to the CRLF. The other CRs are data. If the
/// printer cannot preserve them it must refuse the rewrite, even when a
/// second parse of the result would be valid.
#[test]
fn formatting_never_silently_shortens_a_run_of_carriage_returns() {
    for n in 1..=4 {
        let line = format!("  x{}\r\n", "\r".repeat(n));
        let src = format!("fn f() {{\r\n    \"\"\"\r\n{line}  \"\"\"\r\n}}\r\n");
        match format(&src) {
            Ok(out) => assert_eq!(out, format!("fn f() {{\n  \"\"\"\n{line}  \"\"\"\n}}\n")),
            Err(FormatError::Internal(message)) => {
                assert_eq!(message, "the output changed the tokens")
            }
            Err(e) => panic!("{e}"),
        }
    }
}

/// Blank lines before the first declaration separate a file header
/// from the code. Empty lines before the header itself are discarded.
#[test]
fn an_initial_comment_can_stand_apart_from_the_code() {
    let expected = "# file header\n\nfn f() {}\n";
    assert_eq!(
        check("header", "\n\n# file header\n\n\nfn f() {}\n", 80),
        expected
    );
}

#[test]
fn use_in_parameter_position_is_not_a_uses_clause() {
    let src = "fn f(fs: use Files) { () }";
    assert_eq!(
        tokens(src),
        [
            "fn", "f", "(", "fs", ":", "use", "Files", ")", "{", "(", ")", "}"
        ]
    );
}

#[test]
fn an_empty_error_set_stays_tight() {
    let src = "fn f(g: fn() -> () fails {}) { g() }\n";
    assert_eq!(check("empty set", src, 80), src);
}

/// A pipe at the start of a line in a string is data. It cannot move the
/// keyword that follows the closing delimiter.
#[test]
fn pipe_text_in_a_multiline_string_does_not_move_match() {
    let src = "fn f() {\n  \"\"\"\n    |> words\n  \"\"\" match { _ -> 0 }\n}\n";
    assert_eq!(check("string", src, 80), src);
    let comparison =
        "fn f() {\n  path\n    == \"\"\"\n    |> words\n  \"\"\" match { _ -> 0 }\n}\n";
    assert_eq!(check("comparison", comparison, 80), comparison);
}

/// The formatter rewrites the old guard keyword. An ordinary conditional
/// inside an arm keeps its keyword.
#[test]
fn normalization_rewrites_only_the_if_of_a_guard() {
    let src = "fn f(x) { x match { y if ready -> if y { 1 } else { 2 } } }";
    let normalized = tokens(src);
    assert_eq!(normalized, tokens(&src.replace("y if", "y where")));
    let keywords: Vec<_> = normalized
        .iter()
        .map(String::as_str)
        .filter(|&t| matches!(t, "if" | "where" | "else"))
        .collect();
    assert_eq!(keywords, ["where", "if", "else"]);
}

/// A lambda can contain a binding as its only statement. Its braces
/// distinguish it from an expression body in the normalized tokens.
#[test]
fn a_binding_is_not_an_expression_body() {
    let src = "fn f() { |x| { name = x } }";
    assert_eq!(
        tokens(src),
        [
            "fn", "f", "(", ")", "{", "|", "x", "|", "{", "name", "=", "x", "}", "}"
        ]
    );
}

#[test]
fn a_comment_can_be_the_only_content_of_an_item_list() {
    let src = "effect Storage {\n  # reserved\n}\n";
    assert_eq!(check("comment", src, 80), src);
}

/// The block interrupts the continuation supplied by the outer call's
/// parentheses. A broken `||` chain needs parentheses of its own.
#[test]
fn an_argument_block_delimits_boolean_line_breaks() {
    let src = "fn f() {\n  run(|| {\n    first || second || third\n  })\n}\n";
    assert_eq!(check("wide", src, 80), src);
    assert_eq!(
        check("narrow", src, 20),
        "fn f() {\n  run(|| {\n    (\n      first\n        || second\n        || third\n    )\n  })\n}\n"
    );
}

/// An anonymous function can lose a pair of parentheses around a
/// parameter type. The same normalization does not apply to a named fn.
#[test]
fn normalization_keeps_parentheses_on_named_function_parameter_types() {
    let named = "fn f(g: (fn(Int) -> Int)) { g }";
    let plain = "fn f(g: fn(Int) -> Int) { g }";
    assert_ne!(tokens(named), tokens(plain));
    assert_eq!(
        tokens("fn f() { |g: (fn(Int) -> Int)| g }"),
        tokens("fn f() { |g: fn(Int) -> Int| g }")
    );
}

#[test]
fn blank_lines_separate_arms_but_do_not_precede_the_first() {
    let src = "fn f() {\n  x match {\n\n    A -> 1\n\n    B -> 2\n  }\n}\n";
    let expected = "fn f() {\n  x match {\n    A -> 1\n\n    B -> 2\n  }\n}\n";
    assert_eq!(check("arms", src, 80), expected);
}

#[test]
fn a_return_type_does_not_wrap_its_type_arguments() {
    let src = "fn read() -> Result[String, Failed] {\n  run()\n}\n";
    assert_eq!(check("return", src, 18), src);
}

#[test]
fn a_variant_attribute_breaks_an_inline_enum() {
    let src = "enum State { @tag(\"open\") Open, Closed }\n";
    assert_eq!(
        check("tag", src, 80),
        "enum State {\n  @tag(\"open\")\n  Open\n  Closed\n}\n"
    );
}

/// A recovered type argument can end in a newline. It does not
/// separate statements or change which tokens the uses clause wraps.
#[test]
fn a_trailing_newline_preserves_an_incomplete_effect_argument() {
    let src = "fn f() uses Db[fn() -> Int fails {";
    assert!(matches!(format(src), Err(FormatError::Syntax(_))));
    let expected = tokens(src);
    for suffix in ["\n", " # unfinished\n\n"] {
        assert_eq!(tokens(&format!("{src}{suffix}")), expected);
    }
}
