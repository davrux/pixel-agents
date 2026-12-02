//! An insertion-ordered map keyed by pawn id.
//!
//! The TypeScript keeps characters, pets and karts in JS `Map`s, whose iteration order is the
//! order of insertion (a re-`set` of a live key keeps its place, a `delete` followed by a `set`
//! moves it to the end). Two scene rules depend on that order and nothing else: the character hit
//! test keeps the FIRST of equally front-most characters, the kart hit test keeps the FIRST of
//! equally near karts, and the kart prompt keeps the LAST of equally near ones. A `BTreeMap`
//! would answer by id instead, so the order is kept here, with an index for lookup.

use std::collections::HashMap;

/// A map of `i32` keys that iterates in insertion order.
#[derive(Debug, Clone)]
pub struct Ordered<V> {
    items: Vec<(i32, V)>,
    index: HashMap<i32, usize>,
}

impl<V> Default for Ordered<V> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            index: HashMap::new(),
        }
    }
}

impl<V> Ordered<V> {
    /// An empty map.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// No entries.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The value under `id`.
    pub fn get(&self, id: i32) -> Option<&V> {
        self.index.get(&id).map(|&i| &self.items[i].1)
    }

    /// The value under `id`, mutable.
    pub fn get_mut(&mut self, id: i32) -> Option<&mut V> {
        match self.index.get(&id) {
            Some(&i) => Some(&mut self.items[i].1),
            None => None,
        }
    }

    /// Whether `id` is present.
    pub fn contains(&self, id: i32) -> bool {
        self.index.contains_key(&id)
    }

    /// `Map.prototype.set`: a live key keeps its place, a new one goes last.
    pub fn insert(&mut self, id: i32, v: V) {
        match self.index.get(&id) {
            Some(&i) => self.items[i].1 = v,
            None => {
                self.index.insert(id, self.items.len());
                self.items.push((id, v));
            }
        }
    }

    /// `Map.prototype.delete`.
    pub fn remove(&mut self, id: i32) -> Option<V> {
        let i = self.index.remove(&id)?;
        let (_, v) = self.items.remove(i);
        for slot in self.index.values_mut() {
            if *slot > i {
                *slot -= 1;
            }
        }
        Some(v)
    }

    /// Drops every entry.
    pub fn clear(&mut self) {
        self.items.clear();
        self.index.clear();
    }

    /// Entries in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (i32, &V)> {
        self.items.iter().map(|(k, v)| (*k, v))
    }

    /// Entries in insertion order, mutable.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (i32, &mut V)> {
        self.items.iter_mut().map(|(k, v)| (*k, v))
    }

    /// Values in insertion order.
    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.items.iter().map(|(_, v)| v)
    }

    /// Values in insertion order, mutable.
    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut V> {
        self.items.iter_mut().map(|(_, v)| v)
    }

    /// Keys in insertion order.
    pub fn keys(&self) -> impl Iterator<Item = i32> {
        self.items.iter().map(|(k, _)| *k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insertion_order_survives_a_reinsert_and_moves_on_delete_then_set() {
        let mut m = Ordered::new();
        m.insert(3, "c");
        m.insert(1, "a");
        m.insert(2, "b");
        m.insert(1, "A");
        assert_eq!(m.keys().collect::<Vec<_>>(), [3, 1, 2]);
        assert_eq!(m.get(1), Some(&"A"));
        m.remove(3);
        assert_eq!(m.keys().collect::<Vec<_>>(), [1, 2]);
        assert_eq!(m.get(2), Some(&"b"));
        m.insert(3, "c");
        assert_eq!(m.keys().collect::<Vec<_>>(), [1, 2, 3]);
        assert!(m.remove(9).is_none());
        assert_eq!(m.len(), 3);
    }
}
