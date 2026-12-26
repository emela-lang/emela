//! The packages that a JS output imports (`packages` of `[cmd.compiler]`), from the `import` and
//! `export ... from` of its modules, starting at the entry.
//!
//! A file that is copied to the output but that no module reaches does not count: a host file's
//! neighbours are copied whatever they are.

use std::collections::{BTreeSet, HashMap};

use crate::output::BuildOutput;

/// The modules Node and Bun have without `node:` in front. They are of the host, not packages.
const HOST_MODULES: &[&str] = &[
    "assert",
    "async_hooks",
    "buffer",
    "child_process",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "diagnostics_channel",
    "dns",
    "domain",
    "events",
    "fs",
    "http",
    "http2",
    "https",
    "inspector",
    "module",
    "net",
    "os",
    "path",
    "perf_hooks",
    "process",
    "punycode",
    "querystring",
    "readline",
    "repl",
    "stream",
    "string_decoder",
    "sys",
    "timers",
    "tls",
    "trace_events",
    "tty",
    "url",
    "util",
    "v8",
    "vm",
    "wasi",
    "worker_threads",
    "zlib",
    "bun",
];

/// The names of the packages (`pg`, `@scope/name`), sorted and without duplicates.
pub(crate) fn packages(output: &BuildOutput, entry: &str) -> Vec<String> {
    let files: HashMap<String, &str> = output
        .files
        .iter()
        .map(|file| {
            let path = file.path.to_string_lossy().replace('\\', "/");
            (path, file.text())
        })
        .collect();
    let mut packages = BTreeSet::new();
    let mut seen = BTreeSet::from([entry.to_owned()]);
    let mut work = vec![entry.to_owned()];
    while let Some(path) = work.pop() {
        let Some(text) = files.get(&path) else {
            continue;
        };
        if path.ends_with(".json") {
            continue;
        }
        for specifier in imports(text) {
            if specifier.starts_with("./") || specifier.starts_with("../") {
                if let Some(path) = resolve(&path, &specifier)
                    && seen.insert(path.clone())
                {
                    work.push(path);
                }
            } else if let Some(name) = package_name(&specifier) {
                packages.insert(name.to_owned());
            }
        }
    }
    packages.into_iter().collect()
}

/// `None` for a module of the host, a URL, an absolute path and an import of the package itself
/// (`#name`).
fn package_name(specifier: &str) -> Option<&str> {
    if specifier.is_empty() || specifier.starts_with(['/', '#', '.']) || specifier.contains(':') {
        return None;
    }
    let slashes = if specifier.starts_with('@') { 2 } else { 1 };
    let end = specifier
        .match_indices('/')
        .nth(slashes - 1)
        .map_or(specifier.len(), |(i, _)| i);
    let name = &specifier[..end];
    (!HOST_MODULES.contains(&name)).then_some(name)
}

/// The path in the output of a relative URL in the module `from`. `None` outside of the output.
fn resolve(from: &str, specifier: &str) -> Option<String> {
    let specifier = specifier.split(['?', '#']).next()?;
    let mut segments: Vec<&str> = from.split('/').collect();
    segments.pop();
    for segment in specifier.split('/') {
        match segment {
            "." | "" => {}
            ".." => {
                segments.pop()?;
            }
            name => segments.push(name),
        }
    }
    percent_decode(&segments.join("/"))
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escape = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escape {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

#[derive(Debug, PartialEq)]
enum Token<'a> {
    Word(&'a str),
    Str(&'a str),
    /// A template, a number or a regular expression: a value, whose text does not matter.
    Value,
    Punct(u8),
}

/// The specifiers of the static imports, the re-exports and the `import("...")` of a module.
fn imports(source: &str) -> Vec<String> {
    let tokens = tokens(source);
    let mut out = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        let after_dot = i > 0 && tokens[i - 1] == Token::Punct(b'.');
        let found = match token {
            Token::Word("import") if !after_dot => match &tokens[i + 1..] {
                [Token::Str(s), ..] | [Token::Punct(b'('), Token::Str(s), ..] => Some(*s),
                rest => from_clause(rest),
            },
            Token::Word("export") if !after_dot => match &tokens[i + 1..] {
                rest @ [Token::Punct(b'*' | b'{'), ..] => from_clause(rest),
                _ => None,
            },
            _ => None,
        };
        out.extend(found.map(str::to_owned));
    }
    out
}

/// The specifier after the names of an import or a re-export: `{ a, b as c } from "x"`.
fn from_clause<'a>(tokens: &[Token<'a>]) -> Option<&'a str> {
    for (i, token) in tokens.iter().enumerate() {
        match token {
            Token::Word("from") => {
                if let Some(Token::Str(s)) = tokens.get(i + 1) {
                    return Some(s);
                }
            }
            // A name may be written as a string (`"a-b" as c`).
            Token::Word(_) | Token::Str(_) | Token::Punct(b'*' | b'{' | b'}' | b',') => {}
            _ => return None,
        }
    }
    None
}

/// The tokens of a JS module, as far as finding imports needs them: comments are dropped, and
/// strings, templates and regular expressions are told apart so that their text is not read as
/// code.
fn tokens(source: &str) -> Vec<Token<'_>> {
    let bytes = source.as_bytes();
    let mut out: Vec<Token> = Vec::new();
    // For each open brace, whether it is the `${` of a template.
    let mut braces: Vec<bool> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i = find(bytes, i, b"\n");
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = (find(bytes, i + 2, b"*/") + 2).min(bytes.len());
            }
            b'"' | b'\'' => {
                let end = string_end(bytes, i);
                out.push(Token::Str(source.get(i + 1..end).unwrap_or("")));
                i = end + 1;
            }
            b'`' => i = template(bytes, i + 1, &mut braces, &mut out),
            b'{' => {
                braces.push(false);
                out.push(Token::Punct(b));
                i += 1;
            }
            b'}' => {
                if braces.pop() == Some(true) {
                    i = template(bytes, i + 1, &mut braces, &mut out);
                } else {
                    out.push(Token::Punct(b));
                    i += 1;
                }
            }
            b'/' if starts_value(out.last()) => {
                i = regex_end(bytes, i);
                out.push(Token::Value);
            }
            _ if is_word(b) => {
                let start = i;
                while i < bytes.len() && is_word(bytes[i]) {
                    i += 1;
                }
                out.push(if b.is_ascii_digit() {
                    Token::Value
                } else {
                    Token::Word(&source[start..i])
                });
            }
            _ => {
                if !b.is_ascii_whitespace() {
                    out.push(Token::Punct(b));
                }
                i += 1;
            }
        }
    }
    out
}

/// Every byte of a character outside ASCII counts, so a slice at the ends of a word is valid.
fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || !b.is_ascii()
}

fn find(bytes: &[u8], from: usize, what: &[u8]) -> usize {
    bytes
        .get(from..)
        .and_then(|rest| rest.windows(what.len()).position(|w| w == what))
        .map_or(bytes.len(), |at| from + at)
}

/// The closing quote of the string that opens at `start`, or the end of its line.
fn string_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while i < bytes.len() && bytes[i] != bytes[start] && bytes[i] != b'\n' {
        i += if bytes[i] == b'\\' { 2 } else { 1 };
    }
    i.min(bytes.len())
}

/// Reads the text of a template from `i`: up to its end, or into the code of a `${`.
fn template(bytes: &[u8], mut i: usize, braces: &mut Vec<bool>, out: &mut Vec<Token>) -> usize {
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'`' => {
                out.push(Token::Value);
                return i + 1;
            }
            b'$' if bytes.get(i + 1) == Some(&b'{') => {
                braces.push(true);
                out.push(Token::Punct(b'('));
                return i + 2;
            }
            _ => i += 1,
        }
    }
    bytes.len()
}

/// Whether a `/` after `last` starts a regular expression rather than divides.
fn starts_value(last: Option<&Token>) -> bool {
    match last {
        None => true,
        Some(Token::Value | Token::Str(_)) => false,
        Some(Token::Punct(b)) => !matches!(b, b')' | b']' | b'}'),
        Some(Token::Word(word)) => matches!(
            *word,
            "return"
                | "typeof"
                | "case"
                | "in"
                | "of"
                | "delete"
                | "void"
                | "throw"
                | "new"
                | "else"
                | "do"
                | "instanceof"
                | "yield"
                | "await"
        ),
    }
}

/// After the `/` that closes the regular expression that opens at `start`. Its flags are read as a
/// word.
fn regex_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    let mut class = false;
    while i < bytes.len() && bytes[i] != b'\n' {
        match bytes[i] {
            b'\\' => i += 1,
            b'[' => class = true,
            b']' => class = false,
            b'/' if !class => return i + 1,
            _ => {}
        }
        i += 1;
    }
    i.min(bytes.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::OutputFile;

    #[test]
    fn finds_every_form_of_import() {
        let source = r#"
import "side";
import a from 'one'
import * as b from "two";
import c, { d as e,
  "f-g" as h } from "three"; // import "comment"
export { x } from "four";
export * from "five";
/* import "block" */
const lazy = () => import("six");
const text = "import 'string'";
const t = `import "template" ${await import("seven")} import "rest"`;
const re = /["'`]/; const half = n / 2 / 3;
import.meta.url;
export const from = "no";
export { from };
"#;
        assert_eq!(
            imports(source),
            [
                "side", "one", "two", "three", "four", "five", "six", "seven"
            ]
        );
    }

    #[test]
    fn names_packages() {
        for (specifier, name) in [
            ("pg", Some("pg")),
            ("pg/lib/x.js", Some("pg")),
            ("@scope/name", Some("@scope/name")),
            ("@scope/name/deep", Some("@scope/name")),
            ("node:fs", None),
            ("fs/promises", None),
            ("https://example.com/x.mjs", None),
            ("#internal", None),
            ("/abs.mjs", None),
        ] {
            assert_eq!(package_name(specifier), name, "{specifier}");
        }
    }

    #[test]
    fn follows_the_modules_of_the_output() {
        let output = BuildOutput {
            files: vec![
                OutputFile::new("main.mjs", "import { f } from \"./p/a%20b.mjs\";"),
                OutputFile::new("p/a b.mjs", "import './deep/c.mjs'; import 'used';"),
                OutputFile::new("p/deep/c.mjs", "export * from '../../main.mjs'"),
                OutputFile::new("p/near.mjs", "import 'unused';"),
            ],
            entry: "main.mjs".into(),
        };
        assert_eq!(packages(&output, "main.mjs"), ["used"]);
    }
}
