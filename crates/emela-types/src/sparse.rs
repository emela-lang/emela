//! A map keyed by arena indices that only holds the entries it was given.
//!
//! `la_arena::ArenaMap` is a `Vec<Option<V>>` as long as the largest index inserted. Inference
//! runs per group of definitions, and a group's expressions, patterns and locals have indices
//! spread across the whole program's arenas, so a group-local `ArenaMap` grows to the size of the
//! program and every group pays for it (allocating, zeroing, scanning, dropping). That made
//! checking quadratic in the number of definitions. [`SparseMap`] costs only the group's entries
//! and iterates in index order like `ArenaMap`, so passes that walk it keep their order.
//!
//! The indices are divided into pages of [`PAGE`], and the map has the pages with an entry. The
//! expressions of one body were made together, so nearly all of the slots of their pages are used,
//! and nearly every insertion is on the page of the one before it.

use std::marker::PhantomData;
use std::vec;

use la_arena::{Idx, RawIdx};

/// How many indices a page covers.
const PAGE: usize = 16;

pub(crate) struct SparseMap<IDX, V> {
    /// In index order.
    pages: Vec<Page<V>>,
    /// The position in `pages` of the page of the last insertion.
    last: usize,
    _ty: PhantomData<IDX>,
}

struct Page<V> {
    /// It covers the `PAGE` indices from `number * PAGE`.
    number: u32,
    slots: Box<[Option<V>; PAGE]>,
}

/// The number of the page that covers `idx`, and its slot there.
fn split<T>(idx: Idx<T>) -> (u32, usize) {
    let raw = u32::from(idx.into_raw());
    (raw / PAGE as u32, raw as usize % PAGE)
}

fn idx<T>(number: u32, slot: usize) -> Idx<T> {
    Idx::from_raw(RawIdx::from(number * PAGE as u32 + slot as u32))
}

impl<T, V> SparseMap<Idx<T>, V> {
    pub(crate) fn new() -> Self {
        SparseMap {
            pages: Vec::new(),
            last: 0,
            _ty: PhantomData,
        }
    }

    /// The position of the page `number` in `pages`, or where it would go.
    fn page(&self, number: u32) -> Result<usize, usize> {
        match self.pages.get(self.last) {
            Some(page) if page.number == number => Ok(self.last),
            _ => self.pages.binary_search_by_key(&number, |page| page.number),
        }
    }

    pub(crate) fn insert(&mut self, id: Idx<T>, value: V) -> Option<V> {
        let (number, slot) = split(id);
        self.last = self.page(number).unwrap_or_else(|at| {
            let slots = Box::new([const { None }; PAGE]);
            self.pages.insert(at, Page { number, slots });
            at
        });
        self.pages[self.last].slots[slot].replace(value)
    }

    pub(crate) fn get(&self, id: Idx<T>) -> Option<&V> {
        let (number, slot) = split(id);
        self.pages[self.page(number).ok()?].slots[slot].as_ref()
    }

    pub(crate) fn get_mut(&mut self, id: Idx<T>) -> Option<&mut V> {
        let (number, slot) = split(id);
        let page = self.page(number).ok()?;
        self.pages[page].slots[slot].as_mut()
    }

    /// Entries in index order.
    pub(crate) fn iter(&self) -> impl DoubleEndedIterator<Item = (Idx<T>, &V)> {
        self.pages.iter().flat_map(|page| {
            let slots = page.slots.iter().enumerate();
            slots.filter_map(|(slot, value)| Some((idx(page.number, slot), value.as_ref()?)))
        })
    }

    pub(crate) fn values_mut(&mut self) -> impl Iterator<Item = &mut V> {
        let pages = self.pages.iter_mut();
        pages.flat_map(|page| page.slots.iter_mut().flatten())
    }
}

/// Entries in index order.
impl<T, V> IntoIterator for SparseMap<Idx<T>, V> {
    type Item = (Idx<T>, V);
    type IntoIter = IntoIter<T, V>;

    fn into_iter(self) -> IntoIter<T, V> {
        IntoIter {
            pages: self.pages.into_iter(),
            page: None,
            _ty: PhantomData,
        }
    }
}

pub(crate) struct IntoIter<T, V> {
    pages: vec::IntoIter<Page<V>>,
    /// The page being read, and its next slot.
    page: Option<(Page<V>, usize)>,
    _ty: PhantomData<Idx<T>>,
}

impl<T, V> Iterator for IntoIter<T, V> {
    type Item = (Idx<T>, V);

    fn next(&mut self) -> Option<(Idx<T>, V)> {
        loop {
            if let Some((page, next)) = &mut self.page {
                while let Some(slot) = page.slots.get_mut(*next) {
                    let id = idx(page.number, *next);
                    *next += 1;
                    if let Some(value) = slot.take() {
                        return Some((id, value));
                    }
                }
            }
            self.page = Some((self.pages.next()?, 0));
        }
    }
}

impl<T, V> Default for SparseMap<Idx<T>, V> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use la_arena::{Idx, RawIdx};

    use super::SparseMap;

    fn id(raw: u32) -> Idx<()> {
        Idx::from_raw(RawIdx::from(raw))
    }

    #[test]
    fn iterates_in_index_order_like_arena_map() {
        let mut map = SparseMap::new();
        for raw in [1_000_000, 3, 70_000, 0] {
            map.insert(id(raw), raw);
        }
        let order: Vec<u32> = map.iter().map(|(_, &v)| v).collect();
        assert_eq!(order, [0, 3, 70_000, 1_000_000]);
        assert_eq!(map.get(id(70_000)), Some(&70_000));
        assert_eq!(map.get(id(4)), None);
    }

    /// Whatever the order of the insertions, on one page or across pages.
    #[test]
    fn holds_what_an_ordered_map_holds() {
        let mut map = SparseMap::new();
        let mut ordered = BTreeMap::new();
        let mut raw = 7;
        for i in 0..600 {
            raw = (raw * 77 + 31) % 1_009;
            // Runs of indices, up and down, as the expressions of a body are.
            for run in 0..5 {
                let raw = if i % 2 == 0 { raw + run } else { raw + 5 - run };
                assert_eq!(map.insert(id(raw), i), ordered.insert(raw, i));
            }
        }
        for raw in 0..1_100 {
            assert_eq!(map.get(id(raw)), ordered.get(&raw));
        }
        let entries = |(id, &i): (Idx<()>, &i32)| (u32::from(id.into_raw()), i);
        let expected: Vec<(u32, i32)> = ordered.iter().map(|(&raw, &i)| (raw, i)).collect();
        assert!(map.iter().map(entries).eq(expected.iter().copied()));
        let reversed = expected.iter().rev().copied();
        assert!(map.iter().rev().map(entries).eq(reversed));

        *map.get_mut(id(expected[0].0)).unwrap() = -1;
        for value in map.values_mut() {
            *value += 1;
        }
        let first = (expected[0].0, 0);
        let rest = expected[1..].iter().map(|&(raw, i)| (raw, i + 1));
        let owned = map.into_iter().map(|(id, i)| (u32::from(id.into_raw()), i));
        assert!(owned.eq([first].into_iter().chain(rest)));
    }
}
