//! Exercise the formatter's final safety check with deliberately damaged
//! output. Running the printer alone should never hit these errors.

use super::{FormatError, verify};
use emela_syntax::parse;

#[test]
fn rejects_invalid_output_changed_tokens_and_lost_comments() {
    let before = parse("# sum\nfn f() { 1 + 2 }").syntax();
    for (output, cause) in [
        ("# sum\nfn f() { 1 + }", "the output has a syntax error"),
        ("# sum\nfn f() { 1 - 2 }", "the output changed the tokens"),
        ("fn f() { 1 + 2 }", "the output changed the comments"),
    ] {
        let Err(FormatError::Internal(message)) = verify(&before, output, false) else {
            panic!("expected verification to reject {output}");
        };
        assert!(message.starts_with(cause), "{message}");
    }
    let output = "# sum\nfn f() {\n  1 + 2\n}\n";
    verify(&before, output, false).unwrap();
}
