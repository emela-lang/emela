//! The functions whose code is the same: the module has each of them once.
//!
//! Monomorphisation copies a generic function for every choice of its type arguments. Many copies
//! come out as the same code, because the types differ only where the code does not say so: every
//! type held as a reference is an `i32`. The engine that runs the module then has less to compile.
//!
//! Two functions are the same if they have the same type, their code is equal apart from the
//! functions that it calls, and the functions called at the same place are the same. The definition
//! is recursive, since functions call themselves and each other, and the largest relation that
//! satisfies it is the one that [`merge`] finds: it starts with one class for every type and code,
//! and splits the classes until the functions of each class satisfy the definition. A call of a
//! function then does the same steps as a call of the first function of its class, so the program
//! behaves the same with that one in its place. Nothing in a program or in the runtime compares the
//! indices of functions.
//!
//! A function is also named by its place in the table, which code has as a number. Every function
//! keeps its places, and those of a function that is left out hold the one that stands for it.

use std::hash::Hash;
use std::ops::Range;

use rustc_hash::FxHashMap;
use wasm_encoder::{Encode, Function};
use wasmparser::{BinaryReader, FunctionBody, Operator};

/// The functions that are left of a module.
pub(super) struct Merged {
    /// The type and the code of each, in the order in which they were.
    pub(super) functions: Vec<(u32, Vec<u8>)>,
    /// The index now of what every function was, the imported ones included.
    pub(super) index: Vec<u32>,
}

/// Leaves out every function that is the same as one before it. `functions` are the types and the
/// code of the functions that the module defines, whose indices come after those of `imports`
/// imported ones.
pub(super) fn merge(imports: u32, functions: impl Iterator<Item = (u32, Function)>) -> Merged {
    let functions: Vec<(u32, Code)> = functions
        .map(|(ty, function)| (ty, Code::new(function.into_raw_body())))
        .collect();
    let classes = classes(imports, &functions);
    // The first function of each class, and its index now.
    let mut left: FxHashMap<u32, u32> = FxHashMap::default();
    let mut firsts = Vec::new();
    let mut index: Vec<u32> = (0..imports).collect();
    for (class, function) in classes.iter().zip(&functions) {
        let next = imports + firsts.len() as u32;
        index.push(*left.entry(*class).or_insert_with(|| {
            firsts.push(function);
            next
        }));
    }
    let functions = firsts
        .into_iter()
        .map(|(ty, code)| (*ty, code.calling(&index)))
        .collect();
    Merged { functions, index }
}

/// The class of each function. Functions of one class are the same.
///
/// A class is split by the classes of the functions called at each place. After a split, only the
/// functions that call one that went to another class are looked at again, and of the parts of a
/// class the largest keeps its number. A function therefore goes to another class at most log₂ n
/// times for n functions, and a chain of calls that differs only at its end does not make each step
/// look at every function.
fn classes(imports: u32, functions: &[(u32, Code)]) -> Vec<u32> {
    let mut numbers = FxHashMap::default();
    let mut classes: Vec<u32> = functions
        .iter()
        .map(|(ty, code)| number(&mut numbers, (*ty, code.without_callees())))
        .collect();
    // The functions of each class, and the place of each function among those of its class.
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); numbers.len()];
    let mut place = vec![0; functions.len()];
    for (function, &class) in classes.iter().enumerate() {
        place[function] = members[class as usize].len();
        members[class as usize].push(function);
    }
    // The functions that call each function that the module defines.
    let mut callers: Vec<Vec<usize>> = vec![Vec::new(); functions.len()];
    for (caller, (_, code)) in functions.iter().enumerate() {
        for &(_, callee) in &code.calls {
            if let Some(callee) = callee.checked_sub(imports) {
                let callers = &mut callers[callee as usize];
                if callers.last() != Some(&caller) {
                    callers.push(caller);
                }
            }
        }
    }
    // The functions to look at: at first all of them, then those that call a function that went
    // to another class. The functions of a class that are not queued call the same classes.
    let mut queue: Vec<usize> = (0..functions.len()).collect();
    let mut queued = vec![true; functions.len()];
    let mut next = Vec::new();
    let mut next_queued = vec![false; functions.len()];
    while !queue.is_empty() {
        let splits = splits(imports, functions, &classes, &members, &queue, &queued);
        for (class, groups) in splits {
            let largest = (0..groups.len()).max_by_key(|&i| groups[i].1).unwrap_or(0);
            for (i, (group, _)) in groups.into_iter().enumerate() {
                if i == largest {
                    continue;
                }
                let moved = match group {
                    Group::Queued(functions) => functions,
                    Group::Rest(mut functions) => {
                        let rest = members[class as usize].iter().copied();
                        functions.extend(rest.filter(|&f| !queued[f]));
                        functions
                    }
                };
                let new = members.len();
                members.push(Vec::with_capacity(moved.len()));
                for function in moved {
                    let (old, at) = (classes[function] as usize, place[function]);
                    members[old].swap_remove(at);
                    if let Some(&swapped) = members[old].get(at) {
                        place[swapped] = at;
                    }
                    place[function] = members[new].len();
                    members[new].push(function);
                    classes[function] = new as u32;
                    for &caller in &callers[function] {
                        if !next_queued[caller] {
                            next_queued[caller] = true;
                            next.push(caller);
                        }
                    }
                }
            }
        }
        for &function in &queue {
            queued[function] = false;
        }
        queue.clear();
        std::mem::swap(&mut queue, &mut next);
        std::mem::swap(&mut queued, &mut next_queued);
    }
    classes
}

/// A part of a class: the queued functions that call the same classes, or, for those that call
/// what the functions not queued call, those queued ones and all that are not.
enum Group {
    Queued(Vec<usize>),
    Rest(Vec<usize>),
}

/// The classes that the queued functions split, each with its parts and their sizes, as the
/// classes are now.
fn splits(
    imports: u32,
    functions: &[(u32, Code)],
    classes: &[u32],
    members: &[Vec<usize>],
    queue: &[usize],
    queued: &[bool],
) -> Vec<(u32, Vec<(Group, usize)>)> {
    let callees = |function: usize| -> Vec<(bool, u32)> {
        let calls = functions[function].1.calls.iter();
        calls
            .map(|&(_, callee)| match callee.checked_sub(imports) {
                Some(defined) => (true, classes[defined as usize]),
                None => (false, callee),
            })
            .collect()
    };
    let mut order = Vec::new();
    let mut by_class: FxHashMap<u32, Vec<usize>> = FxHashMap::default();
    for &function in queue {
        let class = classes[function];
        by_class
            .entry(class)
            .or_insert_with(|| {
                order.push(class);
                Vec::new()
            })
            .push(function);
    }
    let mut splits = Vec::new();
    for class in order {
        let here = &by_class[&class];
        let all = &members[class as usize];
        let mut groups: Vec<(Group, usize)> = Vec::new();
        let mut index = FxHashMap::default();
        if let Some(rest) = all.iter().copied().find(|&f| !queued[f]) {
            index.insert(callees(rest), 0);
            groups.push((Group::Rest(Vec::new()), all.len() - here.len()));
        }
        for &function in here {
            let i = *index.entry(callees(function)).or_insert_with(|| {
                groups.push((Group::Queued(Vec::new()), 0));
                groups.len() - 1
            });
            let (Group::Queued(group) | Group::Rest(group)) = &mut groups[i].0;
            group.push(function);
            groups[i].1 += 1;
        }
        if groups.len() > 1 {
            splits.push((class, groups));
        }
    }
    splits
}

/// The number of `key`, counted in the order in which the keys come first.
fn number<K: Hash + Eq>(numbers: &mut FxHashMap<K, u32>, key: K) -> u32 {
    let next = numbers.len() as u32;
    *numbers.entry(key).or_insert(next)
}

/// The locals and the instructions of a function.
struct Code {
    bytes: Vec<u8>,
    /// Where each `call` has the index of the function that it calls, and the index.
    calls: Vec<(Range<usize>, u32)>,
}

impl Code {
    fn new(bytes: Vec<u8>) -> Self {
        let calls = calls(&bytes).expect("the emitted code can be read");
        Code { bytes, calls }
    }

    /// The bytes between the indices of the functions called. The instruction before each index
    /// says that one comes there, so equal bytes have the calls at the same places.
    fn without_callees(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.bytes.len());
        let mut at = 0;
        for (callee, _) in &self.calls {
            out.extend_from_slice(&self.bytes[at..callee.start]);
            at = callee.end;
        }
        out.extend_from_slice(&self.bytes[at..]);
        out
    }

    /// The bytes with the functions called by their indices in `index`.
    fn calling(&self, index: &[u32]) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.bytes.len());
        let mut at = 0;
        for (callee, function) in &self.calls {
            out.extend_from_slice(&self.bytes[at..callee.start]);
            index[*function as usize].encode(&mut out);
            at = callee.end;
        }
        out.extend_from_slice(&self.bytes[at..]);
        out
    }
}

fn calls(bytes: &[u8]) -> wasmparser::Result<Vec<(Range<usize>, u32)>> {
    let mut calls = Vec::new();
    let mut operators = FunctionBody::new(BinaryReader::new(bytes, 0)).get_operators_reader()?;
    while !operators.eof() {
        let start = operators.original_position() as usize;
        if let Operator::Call { function_index } = operators.read()? {
            // The opcode is one byte, and the index is the rest of the instruction.
            let end = operators.original_position() as usize;
            calls.push((start + 1..end, function_index));
        }
    }
    Ok(calls)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a function of a test does.
    #[derive(Clone, Copy)]
    enum Do {
        Call(u32),
        /// Pushes a number and drops it.
        Number(i32),
    }
    use Do::{Call, Number};

    fn function(steps: &[Do]) -> Function {
        let mut function = Function::new([]);
        let mut code = function.instructions();
        for &step in steps {
            match step {
                Call(callee) => code.call(callee),
                Number(n) => code.i32_const(n).drop(),
            };
        }
        code.end();
        function
    }

    /// `merge` of functions given as a type and what they do.
    fn merged(imports: u32, functions: &[(u32, &[Do])]) -> Merged {
        merge(
            imports,
            functions.iter().map(|&(ty, steps)| (ty, function(steps))),
        )
    }

    /// The type of each function left and the functions that it calls.
    fn left(merged: &Merged) -> Vec<(u32, Vec<u32>)> {
        merged
            .functions
            .iter()
            .map(|(ty, code)| (*ty, calls(code).unwrap().into_iter().map(|c| c.1).collect()))
            .collect()
    }

    #[test]
    fn equal_code_calling_the_same_functions() {
        // The copies 2 and 3 call the copies 0 and 1 of another function; 4 calls something else.
        let merged = merged(
            0,
            &[
                (0, &[Number(1)]),
                (0, &[Number(1)]),
                (0, &[Call(0)]),
                (0, &[Call(1)]),
                (0, &[Call(5)]),
                (0, &[Number(2)]),
            ],
        );
        assert_eq!(merged.index, [0, 0, 1, 1, 2, 3]);
        assert_eq!(
            left(&merged),
            [(0, vec![]), (0, vec![0]), (0, vec![3]), (0, vec![])]
        );
    }

    #[test]
    fn functions_that_call_each_other() {
        // Three copies of two functions; the last one ends elsewhere.
        let merged = merged(
            0,
            &[
                (0, &[Call(1)]),
                (0, &[Call(0), Number(1)]),
                (0, &[Call(3)]),
                (0, &[Call(2), Number(1)]),
                (0, &[Call(5)]),
                (0, &[Call(4), Number(2)]),
            ],
        );
        assert_eq!(merged.index, [0, 1, 0, 1, 2, 3]);
        assert_eq!(
            left(&merged),
            [(0, vec![1]), (0, vec![0]), (0, vec![3]), (0, vec![2])]
        );
    }

    #[test]
    fn the_place_of_a_call_counts() {
        let functions: &[(u32, &[Do])] = &[
            (0, &[Call(2), Number(1)]),
            (0, &[Number(1), Call(2)]),
            (0, &[Number(1)]),
            (0, &[Call(2), Call(0)]),
            (0, &[Call(0), Call(2)]),
        ];
        assert_eq!(merged(0, functions).index, [0, 1, 2, 3, 4]);
    }

    #[test]
    fn types_are_apart() {
        let functions: &[(u32, &[Do])] = &[(0, &[Number(1)]), (1, &[Number(1)]), (0, &[Number(1)])];
        let merged = merged(0, functions);
        assert_eq!(merged.index, [0, 1, 0]);
        assert_eq!(left(&merged), [(0, vec![]), (1, vec![])]);
    }

    #[test]
    fn imported_functions_keep_their_indices() {
        // 0 and 1 are imported. A call of an import is the same as a call of that import alone.
        let merged = merged(
            2,
            &[
                (0, &[Call(0)]),
                (0, &[Call(1)]),
                (0, &[Call(0)]),
                (0, &[Call(4), Call(1)]),
            ],
        );
        assert_eq!(merged.index, [0, 1, 2, 3, 2, 4]);
        assert_eq!(left(&merged), [(0, vec![0]), (0, vec![1]), (0, vec![2, 1])]);
    }

    #[test]
    fn an_index_of_another_length() {
        // The index of the last copy takes two bytes, and the one that stands for it takes one.
        let mut functions: Vec<(u32, &[Do])> = vec![(0, &[Number(1)]); 200];
        functions.push((0, &[Number(2), Call(199), Number(3)]));
        let merged = merged(0, &functions);
        assert_eq!(merged.index[199..], [0, 1]);
        let expected = function(&[Number(2), Call(0), Number(3)]).into_raw_body();
        assert_eq!(merged.functions[1].1, expected);
    }

    #[test]
    fn chains_that_differ_at_their_ends() {
        // Each function calls the next. The second chain is a copy of the first, and the third
        // differs from them only at its end, so none of its functions is the same as another.
        let n = 2000;
        let mut functions: Vec<(u32, Vec<Do>)> = Vec::new();
        for (chain, end) in [0, 0, 1].into_iter().enumerate() {
            let first = chain as u32 * (n + 1);
            functions.extend((1..=n).map(|i| (0, vec![Call(first + i)])));
            functions.push((0, vec![Number(end)]));
        }
        let functions: Vec<(u32, &[Do])> = functions.iter().map(|(ty, s)| (*ty, &s[..])).collect();
        let merged = merged(0, &functions);
        let chain: Vec<u32> = (0..=n).collect();
        let other: Vec<u32> = (n + 1..=2 * n + 1).collect();
        assert_eq!(merged.index, [&chain[..], &chain, &other].concat());
    }

    #[test]
    fn a_number_is_not_a_call() {
        // 16 is the opcode of `call`.
        let functions: &[(u32, &[Do])] = &[(0, &[Number(16)]), (0, &[Number(16), Number(16)])];
        let merged = merged(0, functions);
        assert_eq!(merged.index, [0, 1]);
        for ((_, code), (_, steps)) in merged.functions.iter().zip(functions) {
            assert_eq!(*code, function(steps).into_raw_body());
        }
    }
}
