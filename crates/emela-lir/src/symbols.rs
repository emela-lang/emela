//! The symbols of a profiling build (`[cmd.profile]`), shared by the native backends.
//!
//! The symbol of an emitted function that comes from an Emela function is the path of that
//! function (`Main.fib`), then what tells apart the emitted functions that come from the same
//! one: `$` and the type arguments of a copy (`List.map$Int`), or the role of the function
//! (`Main.f$sm`). It is given with an assembler label. GCC writes a label into the assembly as it
//! is, and its assembler accepts only `.` and `$` besides the characters of a C identifier, so
//! every other character of a suffix becomes `$`.

use crate::Function;
use rustc_hash::FxHashSet;

/// A function of the program that comes from an Emela function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    /// The symbol in the executable (`List.map$Int`).
    pub symbol: String,
    /// The name of the function in the emitted code (`e2_List_map_Int_`). GCC records an inlined
    /// function in the debug information under this name, not under its label.
    pub c_name: String,
    /// The path of the Emela function (`emela_core::Origin::path`).
    pub path: String,
    /// The location of its definition (`emela_core::Origin::location`).
    pub location: Option<String>,
    /// Whether the emitted function only calls another emitted function of the same Emela function
    /// (the function that enters a state machine, for one). Right outside a frame of the same
    /// path, its frame is not a call in the program.
    pub wrapper: bool,
}

/// The longest suffix of a symbol. The type arguments of a copy can be long; the symbols stay
/// apart by a number.
const MAX_SUFFIX: usize = 80;

/// The symbols made so far.
#[derive(Debug, Default)]
pub struct Symbols {
    list: Vec<Symbol>,
    taken: FxHashSet<String>,
}

impl Symbols {
    /// The symbol of the function `c_name`, made for `f`. `role` tells it apart from the other
    /// functions made for `f`; it is empty for the function that callers call. `None` for a
    /// function that comes from no Emela function.
    pub fn add(&mut self, f: &Function, c_name: String, role: &str, wrapper: bool) -> Option<&str> {
        let origin = f.origin.as_ref()?;
        let suffix = suffix(&f.name);
        // A local fn is named `outer$inner` in the IR, and its path ends with `inner` already.
        let local = origin.path.rsplit('.').next().unwrap_or_default();
        let rest = suffix
            .strip_prefix('$')
            .and_then(|s| s.strip_prefix(local))
            .filter(|rest| rest.is_empty() || rest.starts_with('$'))
            .unwrap_or(&suffix);
        let mut base = format!("{}{rest}", origin.path);
        if !role.is_empty() {
            base.push('$');
            base.push_str(role);
        }
        let mut symbol = base.clone();
        let mut i = 2;
        while !self.taken.insert(symbol.clone()) {
            symbol = format!("{base}${i}");
            i += 1;
        }
        self.list.push(Symbol {
            symbol,
            c_name,
            path: origin.path.clone(),
            location: origin.location.clone(),
            wrapper,
        });
        self.list.last().map(|s| s.symbol.as_str())
    }

    /// The symbols added so far, in the order they were added.
    pub fn finish(self) -> Vec<Symbol> {
        self.list
    }
}

/// What the name of an IR function adds to the name of the function it was made from (the type
/// arguments of a copy, `$closure0`), with the characters that a symbol can have.
pub fn suffix(name: &str) -> String {
    let Some(start) = name.find(['$', '[', '#']) else {
        return String::new();
    };
    let mut out = String::new();
    for c in name[start..].chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
            out.push(c);
        } else if !out.ends_with('$') {
            out.push('$');
        }
        if out.len() == MAX_SUFFIX {
            break;
        }
    }
    out.truncate(out.trim_end_matches('$').len());
    out
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn suffixes_have_only_dots_and_dollars() {
        assert_eq!(suffix("fib"), "");
        assert_eq!(suffix("List.map[Int]"), "$Int");
        assert_eq!(
            suffix("f[List[Int], (A, B)]$closure0"),
            "$List$Int$A$B$closure0"
        );
        assert_eq!(suffix("User: Show.show#2"), "$2");
        assert_eq!(suffix(&format!("f[{}]", "A".repeat(200))).len(), MAX_SUFFIX);
    }

    #[test]
    fn symbols_start_with_the_path_and_are_unique() {
        let mut f = Function::new("f[Int]");
        let mut symbols = Symbols::default();
        assert_eq!(symbols.add(&f, "e0_f".into(), "", false), None);
        f.origin = Some(Arc::new(emela_core::Origin {
            path: "Main.f".into(),
            location: None,
        }));
        let mut add = |role| {
            symbols
                .add(&f, "e0_f".into(), role, false)
                .unwrap()
                .to_owned()
        };
        assert_eq!(add(""), "Main.f$Int");
        assert_eq!(add("sm"), "Main.f$Int$sm");
        assert_eq!(add(""), "Main.f$Int$2");

        let mut local = Function::new("f$go[Int]");
        local.origin = Some(Arc::new(emela_core::Origin {
            path: "Main.f.go".into(),
            location: None,
        }));
        let symbol = symbols.add(&local, "e1_f_go".into(), "", false);
        assert_eq!(symbol, Some("Main.f.go$Int"));
    }
}
