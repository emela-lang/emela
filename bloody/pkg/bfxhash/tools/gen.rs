//! Generates `testdata/scenarios.txt` for the Blood package `fxmap`: FxHasher values and the
//! iteration order of `std::collections::HashMap<K, V, rustc_hash::FxBuildHasher>` after scripted
//! operations. Run with the stable toolchain on aarch64 (NEON groups of 8 control bytes).
//!
//! Format, one item per line:
//!   hash <x-hex key> <u64>                    FxHasher over a `str`
//!   hash32 <u32> <u64>                        FxHasher over a `u32`
//!   hashpair <x-hex key> <u32> <u64>          over the tuple `(str, u32)`
//!   scenario <name> <str|u32|tiny|set>        starts a scenario on an empty map
//!   ins <key> <value> = <old value or ->      `insert`
//!   ent <key> <value> = <value now stored>    `entry(key).or_insert(value)`
//!   rem <key> = <removed value or ->          `remove`
//!   ret <m>                                   `retain(|_, v| v % m != 0)`
//!   ext <key>:<value>,...                     `extend` from a Vec
//!   res <n>                                   `reserve(n)`
//!   clr                                       `clear`
//!   ord = <cap> <len> <key>,<key>,...         capacity, length and keys in iteration order
//! Keys are `x` followed by the hex of their UTF-8 bytes (`str`, `set`), or decimal (`u32`, `tiny`).

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hash};
use std::fmt::Write;

use rustc_hash::FxBuildHasher;

fn hex(s: &str) -> String {
    let mut out = String::from("x");
    for b in s.bytes() {
        write!(out, "{b:02x}").unwrap();
    }
    out
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A key of one of several shapes: short, 4..=16 bytes, longer than 16, multibyte, empty.
fn str_key(rng: &mut Lcg, i: u64) -> String {
    match rng.below(7) {
        0 => format!("k{i}"),
        1 => format!("w_{i}_abcd"),
        2 => format!("a_long_identifier_number_{i}"),
        3 => format!("名前{i}"),
        4 => String::new(),
        5 => ((b'a' + (i % 26) as u8) as char).to_string(),
        _ => format!("{}{}", "x".repeat((i % 40) as usize), i),
    }
}

trait Key: Clone + Eq + Hash {
    fn show(&self) -> String;
}

impl Key for String {
    fn show(&self) -> String {
        hex(self)
    }
}

impl Key for u32 {
    fn show(&self) -> String {
        self.to_string()
    }
}

impl Key for u8 {
    fn show(&self) -> String {
        self.to_string()
    }
}

enum Op<K> {
    Ins(K, u64),
    Ent(K, u64),
    Rem(K),
    Ret(u64),
    Ext(Vec<(K, u64)>),
    Res(usize),
    Clr,
    Ord,
}

fn run_map<K: Key, V: Default + Clone + Copy>(
    out: &mut String,
    name: &str,
    kind: &str,
    ops: Vec<Op<K>>,
    val: impl Fn(u64) -> V,
    show: impl Fn(V) -> String,
    num: impl Fn(V) -> u64,
) {
    writeln!(out, "scenario {name} {kind}").unwrap();
    let mut map: HashMap<K, V, FxBuildHasher> = HashMap::default();
    for op in ops {
        match op {
            Op::Ins(k, v) => {
                let old = map.insert(k.clone(), val(v));
                let old = old.map_or("-".to_owned(), |o| show(o));
                writeln!(out, "ins {} {v} = {old}", k.show()).unwrap();
            }
            Op::Ent(k, v) => {
                let now = *map.entry(k.clone()).or_insert(val(v));
                writeln!(out, "ent {} {v} = {}", k.show(), show(now)).unwrap();
            }
            Op::Rem(k) => {
                let old = map.remove(&k).map_or("-".to_owned(), |o| show(o));
                writeln!(out, "rem {} = {old}", k.show()).unwrap();
            }
            Op::Ret(m) => {
                map.retain(|_, v| num(*v) % m != 0);
                writeln!(out, "ret {m}").unwrap();
            }
            Op::Ext(items) => {
                let shown: Vec<String> =
                    items.iter().map(|(k, v)| format!("{}:{v}", k.show())).collect();
                map.extend(items.into_iter().map(|(k, v)| (k, val(v))));
                writeln!(out, "ext {}", shown.join(",")).unwrap();
            }
            Op::Res(n) => {
                map.reserve(n);
                writeln!(out, "res {n}").unwrap();
            }
            Op::Clr => {
                map.clear();
                writeln!(out, "clr").unwrap();
            }
            Op::Ord => {
                let keys: Vec<String> = map.keys().map(Key::show).collect();
                writeln!(out, "ord = {} {} {}", map.capacity(), map.len(), keys.join(",")).unwrap();
            }
        }
    }
    writeln!(out, "end").unwrap();
}

fn run_set(out: &mut String, name: &str, ops: Vec<Op<String>>) {
    writeln!(out, "scenario {name} set").unwrap();
    let mut set: HashSet<String, FxBuildHasher> = HashSet::default();
    for op in ops {
        match op {
            Op::Ins(k, _) => {
                let new = set.insert(k.clone());
                writeln!(out, "ins {} 0 = {}", k.show(), if new { "-" } else { "0" }).unwrap();
            }
            Op::Rem(k) => {
                let had = set.remove(&k);
                writeln!(out, "rem {} = {}", k.show(), if had { "0" } else { "-" }).unwrap();
            }
            Op::Ord => {
                let keys: Vec<String> = set.iter().map(Key::show).collect();
                writeln!(out, "ord = {} {} {}", set.capacity(), set.len(), keys.join(",")).unwrap();
            }
            _ => unreachable!(),
        }
    }
    writeln!(out, "end").unwrap();
}

/// Random operations over a pool of keys, with an `ord` after each step.
fn random_ops<K: Clone>(rng: &mut Lcg, pool: &[K], steps: usize, weights: [u64; 4]) -> Vec<Op<K>> {
    let mut ops = Vec::new();
    let total: u64 = weights.iter().sum();
    for step in 0..steps {
        let k = pool[rng.below(pool.len() as u64) as usize].clone();
        let r = rng.below(total);
        let v = step as u64 + 1;
        if r < weights[0] {
            ops.push(Op::Ins(k, v));
        } else if r < weights[0] + weights[1] {
            ops.push(Op::Ent(k, v));
        } else if r < weights[0] + weights[1] + weights[2] {
            ops.push(Op::Rem(k));
        } else {
            ops.push(Op::Ret(2 + rng.below(3)));
        }
        if step % 5 == 0 || step + 1 == steps {
            ops.push(Op::Ord);
        }
    }
    ops
}

fn hash_one<T: Hash>(t: &T) -> u64 {
    FxBuildHasher.hash_one(t)
}

fn main() {
    let mut out = String::new();
    let mut rng = Lcg(0x5eed);

    // Hashes of strings of every length from 0 to 70, and of chosen keys.
    let mut keys: Vec<String> = Vec::new();
    for n in 0..=70usize {
        let s: String = (0..n).map(|i| (b'a' + ((i * 7 + n) % 26) as u8) as char).collect();
        keys.push(s);
    }
    for i in 0..60 {
        keys.push(str_key(&mut rng, i));
    }
    keys.extend(["Int", "String", "Option", "External", "é", "ü", "日本語のテキスト", "\u{1F600}"].map(String::from));
    for k in &keys {
        writeln!(out, "hash {} {}", hex(k), hash_one(&k.as_str())).unwrap();
    }
    for n in [0u32, 1, 2, 7, 255, 256, 65535, 65536, 1 << 31, u32::MAX] {
        writeln!(out, "hash32 {n} {}", hash_one(&n)).unwrap();
    }
    for (k, n) in [("", 0u32), ("a", 1), ("Main", 42), ("a_long_identifier_number_7", 9)] {
        writeln!(out, "hashpair {} {n} {}", hex(k), hash_one(&(k, n))).unwrap();
    }
    for (n, b) in [(0u64, true), (12345, false)] {
        writeln!(out, "hashu64 {n} {}", hash_one(&n)).unwrap();
        writeln!(out, "hashbool {b} {}", hash_one(&b)).unwrap();
    }
    for n in [-1i64, -42, 7] {
        writeln!(out, "hashi64 {n} {}", hash_one(&n)).unwrap();
    }

    // Growing maps of strings, ord after each insert up to 200 keys.
    for seed in 0..4u64 {
        let mut r = Lcg(seed + 100);
        let mut ops = Vec::new();
        for i in 0..200u64 {
            ops.push(Op::Ins(str_key(&mut r, i), i));
            if i < 16 || i % 13 == 0 || i == 199 {
                ops.push(Op::Ord);
            }
        }
        run_map(&mut out, &format!("grow{seed}"), "str", ops, |v| v, |v| v.to_string(), |v| v);
    }
    // Re-inserting an existing key exactly at capacity boundaries grows the table (insert), but
    // `entry` of an existing key does not.
    for (name, use_entry) in [("refill_insert", false), ("refill_entry", true)] {
        let mut ops = Vec::new();
        let names: Vec<String> = (0..60).map(|i| format!("k{i}")).collect();
        for (i, k) in names.iter().enumerate() {
            ops.push(Op::Ins(k.clone(), i as u64));
            for back in [0usize, i / 2] {
                let again = names[back].clone();
                ops.push(if use_entry {
                    Op::Ent(again, 1000 + i as u64)
                } else {
                    Op::Ins(again, 1000 + i as u64)
                });
                if i % 3 == 0 || i < 12 {
                    ops.push(Op::Ord);
                }
            }
        }
        run_map(&mut out, name, "str", ops, |v| v, |v| v.to_string(), |v| v);
    }
    // Removals: DELETED and EMPTY tombstones, then growth by rehash in place.
    {
        let mut ops = Vec::new();
        let names: Vec<String> = (0..120).map(|i| format!("w_{i}_abcd")).collect();
        for (i, k) in names.iter().enumerate().take(100) {
            ops.push(Op::Ins(k.clone(), i as u64));
        }
        ops.push(Op::Ord);
        for (i, k) in names.iter().enumerate().take(90) {
            ops.push(Op::Rem(k.clone()));
            if i % 6 == 0 || i > 80 {
                ops.push(Op::Ord);
            }
        }
        for (i, k) in names.iter().enumerate() {
            ops.push(Op::Ins(k.clone(), 500 + i as u64));
            if i % 6 == 0 || i < 10 {
                ops.push(Op::Ord);
            }
        }
        run_map(&mut out, "remove_and_rehash", "str", ops, |v| v, |v| v.to_string(), |v| v);
    }
    // Tombstones: a table filled to its capacity loses most entries, mostly as DELETED bytes, so
    // the next inserts rehash in place instead of growing.
    for cap in [3usize, 7, 14, 28, 56, 112, 224] {
        let mut ops = Vec::new();
        let names: Vec<String> = (0..cap * 2).map(|i| format!("t{i}_{cap}")).collect();
        for (i, k) in names.iter().enumerate().take(cap) {
            ops.push(Op::Ins(k.clone(), i as u64));
        }
        ops.push(Op::Ord);
        for k in names.iter().take(cap - cap / 4 - 1) {
            ops.push(Op::Rem(k.clone()));
        }
        ops.push(Op::Ord);
        for (i, k) in names.iter().enumerate().skip(cap) {
            ops.push(Op::Ins(k.clone(), i as u64));
            if i % 3 == 0 {
                ops.push(Op::Ord);
            }
        }
        ops.push(Op::Ord);
        run_map(&mut out, &format!("tombstones{cap}"), "str", ops, |v| v, |v| v.to_string(), |v| v);
    }
    // Random mixes over small and large pools.
    for (i, (pool_size, steps)) in [(5usize, 120usize), (12, 300), (40, 600), (150, 900)].into_iter().enumerate() {
        let mut r = Lcg(7 + i as u64);
        let pool: Vec<String> = (0..pool_size as u64).map(|j| str_key(&mut r, j)).collect();
        let ops = random_ops(&mut r, &pool, steps, [5, 3, 3, 1]);
        run_map(&mut out, &format!("mix{i}"), "str", ops, |v| v, |v| v.to_string(), |v| v);
    }
    // Retain, extend, reserve, clear.
    {
        let mut r = Lcg(99);
        let pool: Vec<String> = (0..80).map(|j| str_key(&mut r, j)).collect();
        let mut ops = Vec::new();
        ops.push(Op::Ext(pool.iter().take(30).cloned().zip(0..).collect()));
        ops.push(Op::Ord);
        ops.push(Op::Ext(pool.iter().skip(20).take(30).cloned().zip(100..).collect()));
        ops.push(Op::Ord);
        ops.push(Op::Ret(3));
        ops.push(Op::Ord);
        ops.push(Op::Res(100));
        ops.push(Op::Ord);
        for (k, v) in pool.iter().skip(50).cloned().zip(200..) {
            ops.push(Op::Ins(k, v));
        }
        ops.push(Op::Ord);
        ops.push(Op::Clr);
        ops.push(Op::Ord);
        ops.push(Op::Ext(pool.iter().take(10).cloned().zip(300..).collect()));
        ops.push(Op::Ord);
        run_map(&mut out, "bulk", "str", ops, |v| v, |v| v.to_string(), |v| v);
    }
    // u32 keys.
    {
        let mut r = Lcg(3);
        let pool: Vec<u32> = (0..100u32).map(|j| j.wrapping_mul(2654435761) ^ (j << 3)).chain(0..60).collect();
        let ops = random_ops(&mut r, &pool, 700, [6, 2, 3, 1]);
        run_map(&mut out, "u32", "u32", ops, |v| v, |v| v.to_string(), |v| v);
    }
    // One-byte entries: `HashMap<u8, ()>`, whose smallest table has 8 buckets.
    {
        let mut r = Lcg(5);
        let pool: Vec<u8> = (0..=255u8).collect();
        let ops = random_ops(&mut r, &pool, 500, [6, 0, 3, 0]);
        run_map(&mut out, "tiny", "tiny", ops, |_| (), |_| "0".to_owned(), |_| 0);
    }
    // Sets of strings.
    {
        let mut r = Lcg(11);
        let pool: Vec<String> = (0..50).map(|j| str_key(&mut r, j)).collect();
        let ops: Vec<Op<String>> = random_ops(&mut r, &pool, 400, [6, 0, 3, 0]);
        run_set(&mut out, "set", ops);
    }
    print!("{out}");
}
