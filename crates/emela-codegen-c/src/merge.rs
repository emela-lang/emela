//! The functions whose C is the same: the output has each of them once.
//!
//! Monomorphisation copies a generic function for every choice of its type arguments. Many copies
//! come out as the same C, because the types differ only where the C does not say so: every type
//! held as a reference is an `em_ref`. The C compiler then has less to read and to compile.
//!
//! Two functions are the same if their texts are equal apart from the functions that they name,
//! and the functions named at the same place are the same. The definition is recursive, since
//! functions name themselves and each other, and the largest relation that satisfies it is the
//! one that [`representatives`] finds: it starts with one class for every text, and splits the
//! classes until the functions of each class satisfy the definition. A call of a function then
//! does the same steps as a call of the first function of its class, so the program behaves the
//! same with that one in its place. Nothing in a program or in the runtime compares the addresses
//! of functions.
//!
//! Only copies of one Emela function are merged, which the caller says with a group: a symbol of
//! a profiling build starts with the path of the one function that it comes from, and a profiling
//! build has the functions of any other build (`[cmd.profile]`). A constant stays apart from
//! every function, because its C names its own cell.

use std::hash::Hash;

use rustc_hash::FxHashMap;

use crate::names::{Part, parts};

/// For each function, the first function that is the same: its own index, if no function before
/// it is. `functions` is the group of each function and its C, in which every function it names,
/// itself too, is a [`placeholder`](crate::names::placeholder).
pub(crate) fn representatives<'a, G: Hash + Eq>(
    functions: impl Iterator<Item = (G, &'a str)>,
) -> Vec<usize> {
    let mut classes = FxHashMap::default();
    let (mut class, mut named) = (Vec::new(), Vec::new());
    for (group, c) in functions {
        let mut texts = Vec::new();
        let mut names = Vec::new();
        for part in parts(c) {
            match part {
                Part::Text(text) => texts.push(text),
                Part::Function(index) => names.push(index),
            }
        }
        class.push(number(&mut classes, (group, texts)));
        named.push(names);
    }
    let mut count = classes.len();
    loop {
        let mut classes = FxHashMap::default();
        class = class
            .iter()
            .zip(&named)
            .map(|(&own, names)| {
                let names: Vec<usize> = names.iter().map(|&f| class[f]).collect();
                number(&mut classes, (own, names))
            })
            .collect();
        // The classes are only ever split, so the same number of them are the same classes.
        if classes.len() == count {
            break;
        }
        count = classes.len();
    }
    let mut first = FxHashMap::default();
    let in_order = class.iter().enumerate();
    in_order
        .map(|(f, &class)| *first.entry(class).or_insert(f))
        .collect()
}

/// The number of `key`, counted in the order in which the keys come first.
fn number<K: Hash + Eq>(numbers: &mut FxHashMap<K, usize>, key: K) -> usize {
    let next = numbers.len();
    *numbers.entry(key).or_insert(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::placeholder;

    /// `representatives` of functions given as a group and a text in which `@3` names function 3.
    fn merged(functions: &[(&str, &str)]) -> Vec<usize> {
        let texts: Vec<String> = functions
            .iter()
            .map(|(_, c)| {
                let mut parts = c.split('@');
                let mut out = parts.next().unwrap().to_owned();
                for part in parts {
                    let end = part.find(|c: char| !c.is_ascii_digit());
                    let (index, rest) = part.split_at(end.unwrap_or(part.len()));
                    out.push_str(&placeholder(index.parse().unwrap()));
                    out.push_str(rest);
                }
                out
            })
            .collect();
        representatives(
            functions
                .iter()
                .map(|&(group, _)| group)
                .zip(texts.iter().map(String::as_str)),
        )
    }

    #[test]
    fn equal_texts_naming_the_same_functions() {
        // The copies 2 and 3 call the copies 0 and 1 of another function; 4 calls something else.
        assert_eq!(
            merged(&[
                ("g", "@0() { a; }"),
                ("g", "@1() { a; }"),
                ("f", "@2() { @0(); }"),
                ("f", "@3() { @1(); }"),
                ("f", "@4() { @5(); }"),
                ("g", "@5() { b; }"),
            ]),
            [0, 0, 2, 2, 4, 5]
        );
    }

    #[test]
    fn functions_that_name_each_other() {
        // Three copies of `even` and `odd`; the last one ends elsewhere.
        assert_eq!(
            merged(&[
                ("even", "@0() { @1(); }"),
                ("odd", "@1() { @0(); a; }"),
                ("even", "@2() { @3(); }"),
                ("odd", "@3() { @2(); a; }"),
                ("even", "@4() { @5(); }"),
                ("odd", "@5() { @4(); b; }"),
            ]),
            [0, 1, 0, 1, 4, 5]
        );
    }

    #[test]
    fn the_place_of_a_name_counts() {
        assert_eq!(
            merged(&[("f", "a@2b"), ("f", "ab@2"), ("g", "c")]),
            [0, 1, 2]
        );
        assert_eq!(
            merged(&[("f", "@2 @3"), ("f", "@3 @2"), ("g", "a"), ("g", "b")]),
            [0, 1, 2, 3]
        );
    }

    #[test]
    fn groups_are_apart() {
        assert_eq!(merged(&[("f", "a"), ("g", "a"), ("f", "a")]), [0, 1, 0]);
    }
}
