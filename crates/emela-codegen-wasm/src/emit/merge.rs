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
fn classes(imports: u32, functions: &[(u32, Code)]) -> Vec<u32> {
    let mut numbers = FxHashMap::default();
    let mut classes: Vec<u32> = functions
        .iter()
        .map(|(ty, code)| number(&mut numbers, (*ty, code.without_callees())))
        .collect();
    let mut count = numbers.len();
    loop {
        let mut numbers = FxHashMap::default();
        let class_of = |callee: u32| match callee.checked_sub(imports) {
            Some(defined) => (true, classes[defined as usize]),
            None => (false, callee),
        };
        let split = classes
            .iter()
            .zip(functions)
            .map(|(&own, (_, code))| {
                let callees: Vec<_> = code.calls.iter().map(|&(_, f)| class_of(f)).collect();
                number(&mut numbers, (own, callees))
            })
            .collect();
        classes = split;
        // The classes are only ever split, so the same number of them are the same classes.
        if numbers.len() == count {
            return classes;
        }
        count = numbers.len();
    }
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
