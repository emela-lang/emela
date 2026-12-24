//! Reads one command per line from standard input and prints each result on one line:
//!
//! - `check <JSON string>`, `format <JSON string>`, `compile <JSON string>`: the function's
//!   result for the decoded source;
//! - `new`: starts a new `LspSession` (prints nothing);
//! - `send <JSON string>`: the session's answer to the decoded message.
//!
//! The results are JSON without newlines, so one line each.
use std::io::BufRead;

fn main() {
    let mut session = emela_playground::LspSession::new();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("standard input is text");
        let (command, argument) = line.split_once(' ').unwrap_or((&line, ""));
        let text = || serde_json::from_str::<String>(argument).expect("a JSON string");
        let out = match command {
            "check" => emela_playground::check(&text()),
            "format" => emela_playground::format(&text()),
            "compile" => emela_playground::compile(&text()),
            "send" => session.send(&text()),
            "new" => {
                session = emela_playground::LspSession::new();
                continue;
            }
            _ => panic!("unknown command `{command}`"),
        };
        println!("{out}");
    }
}
