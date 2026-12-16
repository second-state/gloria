//! The dictionary of a dictionary shape: the properties of one object in the order of their addition
//! (docs/js-engine-design.md, section 3).
//!
//! The entries are in one list. A small dictionary has no table: the search reads the list. A larger one has an
//! index, a hash table whose cells are the places of the entries. Thus an entry of a prototype object needs about
//! 22 bytes, not the 60 bytes of a `HashMap` with a list of the keys.

use crate::heap::{FastHasher, PropKey};
use std::hash::{Hash, Hasher};

/// A dictionary with more entries has an index.
const LINEAR: usize = 8;
/// The slot of an entry that the dictionary removed. No object has so many slots.
const DEAD: u32 = u32::MAX;

fn hash_of(key: impl Hash) -> usize {
    let mut h = FastHasher::default();
    key.hash(&mut h);
    h.finish() as usize
}

/// A search through more cells than this is the work of keys that a script selected.
const LONG: usize = 1024;

/// A hash table with open addresses. A cell has the place of an item in a list of its owner plus 1, or 0.
#[derive(Clone, Default)]
pub(crate) struct Index {
    cells: Box<[u32]>,
    /// The factor that selects the hash function. A script can calculate keys that have one place with one function.
    factor: u64,
}

impl Index {
    /// Make a table for `n` items: at most 3/4 of the cells are in use.
    fn with_room(n: usize, factor: u64) -> Index {
        Index { cells: vec![0; (n * 4 / 3 + 1).next_power_of_two()].into_boxed_slice(), factor }
    }

    /// The first cell for a hash.
    fn start(&self, hash: usize, mask: usize) -> usize {
        let h = (hash as u64).wrapping_mul(self.factor);
        (h ^ h >> 32) as usize & mask
    }

    /// Remove all items and use another hash function.
    fn next_function(&mut self) {
        self.cells.fill(0);
        self.factor = self.factor.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }

    /// The table has space for `n` items.
    fn has_room(&self, n: usize) -> bool {
        n * 4 <= self.cells.len() * 3
    }

    fn find(&self, hash: usize, same: impl Fn(usize) -> bool) -> Option<usize> {
        let mask = self.cells.len().checked_sub(1)?;
        let mut i = self.start(hash, mask);
        loop {
            match self.cells[i] {
                0 => return None,
                at if same(at as usize - 1) => return Some(at as usize - 1),
                _ => i = (i + 1) & mask,
            }
        }
    }

    /// Return false if the search for an empty cell was long.
    fn insert(&mut self, hash: usize, at: usize) -> bool {
        let mask = self.cells.len() - 1;
        let start = self.start(hash, mask);
        let mut i = start;
        while self.cells[i] != 0 {
            i = (i + 1) & mask;
        }
        self.cells[i] = at as u32 + 1;
        i.wrapping_sub(start) & mask < LONG
    }

    pub(crate) fn bytes(&self) -> usize {
        self.cells.len() * 4
    }
}

/// A list without equal items. The place of an item does not change.
pub(crate) struct UniqueList<T> {
    list: Vec<T>,
    index: Index,
}

impl<T> Default for UniqueList<T> {
    fn default() -> UniqueList<T> {
        UniqueList { list: Vec::new(), index: Index::default() }
    }
}

impl<T: PartialEq> UniqueList<T> {
    /// The place of the item. The list gets the item if it is not there. `hash` is the same for equal items.
    pub(crate) fn place(&mut self, item: T, hash: impl Fn(&T) -> usize) -> usize {
        let h = hash_of(hash(&item));
        if let Some(i) = self.index.find(h, |i| self.list[i] == item) {
            return i;
        }
        self.list.push(item);
        let n = self.list.len();
        if self.index.has_room(n) {
            self.index.insert(h, n - 1);
        } else {
            self.index = Index::with_room(n * 3 / 2, 1);
            for (i, item) in self.list.iter().enumerate() {
                self.index.insert(hash_of(hash(item)), i);
            }
        }
        n - 1
    }

    pub(crate) fn get(&self, i: usize) -> &T {
        &self.list[i]
    }

    pub(crate) fn bytes(&self) -> usize {
        self.list.capacity() * std::mem::size_of::<T>() + self.index.bytes()
    }
}

#[derive(Clone, Copy)]
struct Entry {
    key: PropKey,
    slot: u32,
    flags: u8,
}

/// The properties of a dictionary shape: only one object owns it. It can change in place.
#[derive(Clone, Default)]
pub struct Dict {
    entries: Vec<Entry>,
    /// Empty while the dictionary is small.
    index: Index,
    /// The number of the dead entries in `entries`.
    dead: usize,
}

impl Dict {
    fn place(&self, key: PropKey) -> Option<usize> {
        if self.index.cells.is_empty() {
            self.entries.iter().position(|e| e.key == key && e.slot != DEAD)
        } else {
            self.index.find(hash_of(key), |i| {
                let e = &self.entries[i];
                e.key == key && e.slot != DEAD
            })
        }
    }

    /// The slot and the attributes of a property.
    #[inline]
    pub fn get(&self, key: PropKey) -> Option<(u32, u8)> {
        self.place(key).map(|i| (self.entries[i].slot, self.entries[i].flags))
    }

    /// Add a property at the end, or change the slot and the attributes of a property that is there.
    pub fn insert(&mut self, key: PropKey, slot: u32, flags: u8) {
        if let Some(i) = self.place(key) {
            (self.entries[i].slot, self.entries[i].flags) = (slot, flags);
            return;
        }
        self.entries.push(Entry { key, slot, flags });
        let n = self.entries.len();
        if n <= LINEAR && self.index.cells.is_empty() {
            return;
        }
        if !self.index.has_room(n) {
            self.make_index(n * 3 / 2);
        } else if !self.index.insert(hash_of(key), n - 1) {
            self.index.next_function();
            self.make_index(n * 3 / 2);
        }
    }

    /// Remove a property. Return its slot and its attributes.
    pub fn remove(&mut self, key: PropKey) -> Option<(u32, u8)> {
        let i = self.place(key)?;
        let e = self.entries[i];
        self.entries[i].slot = DEAD;
        self.dead += 1;
        if self.dead * 2 > self.entries.len() {
            self.entries.retain(|e| e.slot != DEAD);
            self.dead = 0;
            if !self.index.cells.is_empty() {
                self.make_index(self.entries.len());
            }
        }
        Some((e.slot, e.flags))
    }

    fn make_index(&mut self, room: usize) {
        self.index = Index::with_room(room, self.index.factor.max(1));
        while !self.entries.iter().enumerate().all(|(i, e)| self.index.insert(hash_of(e.key), i)) {
            self.index.next_function();
        }
    }

    /// The keys and the attributes, in the order of their addition.
    pub fn iter(&self) -> impl Iterator<Item = (PropKey, u8)> + '_ {
        self.entries.iter().filter(|e| e.slot != DEAD).map(|e| (e.key, e.flags))
    }

    /// Make a dictionary from entries with different keys.
    pub(crate) fn from_entries(list: impl ExactSizeIterator<Item = (PropKey, u32, u8)>) -> Dict {
        let mut d = Dict::default();
        d.entries.reserve_exact(list.len());
        d.entries.extend(list.map(|(key, slot, flags)| Entry { key, slot, flags }));
        if d.entries.len() > LINEAR {
            d.make_index(d.entries.len());
        }
        d
    }

    /// Free the space that has no entry.
    pub(crate) fn shrink(&mut self) {
        self.entries.shrink_to_fit();
        if self.entries.len() > LINEAR && self.index.cells.len() > (self.entries.len() * 4 / 3 + 1).next_power_of_two() {
            self.make_index(self.entries.len());
        }
    }

    /// The bytes of the list and of the index.
    pub(crate) fn bytes(&self) -> usize {
        self.entries.capacity() * std::mem::size_of::<Entry>() + self.index.bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_is_small() {
        assert_eq!(std::mem::size_of::<Entry>(), 16);
    }

    /// Random changes give the same result as a map with a list of its keys.
    #[test]
    fn a_dictionary_is_a_map_with_an_order() {
        let mut seed = 7u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % n
        };
        for keys in [6, 12, 40, 3000] {
            let mut d = Dict::default();
            let mut model: Vec<(PropKey, u32, u8)> = Vec::new();
            for step in 0..10_000 {
                let key = PropKey::Index(random(keys));
                let found = model.iter().position(|e| e.0 == key);
                if random(3) == 0 {
                    assert_eq!(d.remove(key), found.map(|i| (model[i].1, model[i].2)));
                    if let Some(i) = found {
                        model.remove(i);
                    }
                } else {
                    let flags = random(8) as u8;
                    d.insert(key, step, flags);
                    match found {
                        Some(i) => (model[i].1, model[i].2) = (step, flags),
                        None => model.push((key, step, flags)),
                    }
                }
                if random(500) == 0 {
                    d.shrink();
                }
                assert_eq!(d.get(key), model.iter().find(|e| e.0 == key).map(|e| (e.1, e.2)));
                assert_eq!(d.get(PropKey::Index(keys)), None);
            }
            assert_eq!(d.iter().collect::<Vec<_>>(), model.iter().map(|e| (e.0, e.2)).collect::<Vec<_>>());
            let copy = Dict::from_entries(model.iter().copied());
            assert!(model.iter().all(|e| copy.get(e.0) == Some((e.1, e.2))));
        }
    }
}
