//! The reference table of one session: every live structure by refId with its reference count
//! (`ReferenceTracker`), and the three shapes a structure can have.

use super::types::{Child, CollKind};
use super::value::Value;
use crate::state::Collection;
use std::collections::{HashMap, HashSet};

/// What a structure is to the typed mirror, decided where it is attached (never from its type
/// id, which varies per server build).
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) enum Role {
    #[default]
    None,
    Root,
    /// The map holding one collection's entries.
    Map(Collection),
    /// One entry of a collection, by map key.
    Entry(Collection, String),
    Race,
    FurnitureOn,
    Slicks,
    /// `TvScreenSync.delays` of the television at this key.
    TvDelays(String),
}

/// A schema instance: one slot per field index, `None` until a value arrives.
#[derive(Debug, Clone)]
pub(crate) struct SchemaNode {
    pub ty: u32,
    pub fields: Vec<Option<Value>>,
    pub role: Role,
}

/// Insertion-ordered map with O(1) lookup (a JS `Map`: re-setting a key keeps its place, a
/// deleted and re-added key goes to the end).
#[derive(Debug, Clone)]
pub(crate) struct OrderedMap<V> {
    slots: Vec<Option<(String, V)>>,
    index: HashMap<String, usize>,
    live: usize,
}

impl<V> Default for OrderedMap<V> {
    fn default() -> Self {
        OrderedMap {
            slots: Vec::new(),
            index: HashMap::new(),
            live: 0,
        }
    }
}

impl<V> OrderedMap<V> {
    pub(crate) fn get(&self, k: &str) -> Option<&V> {
        self.index
            .get(k)
            .and_then(|&i| self.slots[i].as_ref())
            .map(|(_, v)| v)
    }

    pub(crate) fn insert(&mut self, k: String, v: V) {
        if let Some(&i) = self.index.get(&k)
            && let Some(slot) = self.slots[i].as_mut()
        {
            slot.1 = v;
            return;
        }
        self.index.insert(k.clone(), self.slots.len());
        self.slots.push(Some((k, v)));
        self.live += 1;
    }

    pub(crate) fn remove(&mut self, k: &str) -> Option<V> {
        let i = self.index.remove(k)?;
        let (_, v) = self.slots[i].take()?;
        self.live -= 1;
        if self.slots.len() > 32 && self.live * 2 < self.slots.len() {
            let old = std::mem::take(&mut self.slots);
            self.index.clear();
            for (key, val) in old.into_iter().flatten() {
                self.index.insert(key.clone(), self.slots.len());
                self.slots.push(Some((key, val)));
            }
        }
        Some(v)
    }

    pub(crate) fn clear(&mut self) {
        self.slots.clear();
        self.index.clear();
        self.live = 0;
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&String, &V)> {
        self.slots.iter().flatten().map(|(k, v)| (k, v))
    }
}

/// `MapSchema`: wire index to key (the journal) and key to value.
#[derive(Debug, Clone)]
pub(crate) struct MapNode {
    pub child: Child,
    pub role: Role,
    pub keys: HashMap<u32, String>,
    pub items: OrderedMap<Value>,
}

/// `ArraySchema`: `None` is a hole (a deleted or never-written slot), removed at the end of the
/// structure's operations.
#[derive(Debug, Clone)]
pub(crate) struct ArrayNode {
    pub child: Child,
    pub role: Role,
    pub items: Vec<Option<Value>>,
    pub needs_compaction: bool,
}

/// `SetSchema`, `CollectionSchema` and `StreamSchema`: values by wire index. No collection of
/// these kinds exists in the state this client reads; they are decoded so a handshake that
/// declares one does not break the stream.
#[derive(Debug, Clone)]
pub(crate) struct SetNode {
    pub kind: CollKind,
    pub child: Child,
    pub items: OrderedMap<Value>,
}

/// A structure in the reference table.
#[derive(Debug, Clone)]
pub(crate) enum Node {
    Schema(SchemaNode),
    Map(MapNode),
    Array(ArrayNode),
    Set(SetNode),
}

impl Node {
    pub(crate) fn role(&self) -> &Role {
        static NONE: Role = Role::None;
        match self {
            Node::Schema(n) => &n.role,
            Node::Map(n) => &n.role,
            Node::Array(n) => &n.role,
            Node::Set(_) => &NONE,
        }
    }

    pub(crate) fn set_role(&mut self, role: Role) {
        match self {
            Node::Schema(n) => n.role = role,
            Node::Map(n) => n.role = role,
            Node::Array(n) => n.role = role,
            Node::Set(_) => {}
        }
    }

    /// Every child refId this structure currently holds (what garbage collection releases).
    pub(crate) fn child_refs(&self) -> Vec<u32> {
        match self {
            Node::Schema(n) => n
                .fields
                .iter()
                .flatten()
                .filter_map(Value::as_ref_id)
                .collect(),
            Node::Map(n) => n.items.iter().filter_map(|(_, v)| v.as_ref_id()).collect(),
            Node::Array(n) => n
                .items
                .iter()
                .flatten()
                .filter_map(Value::as_ref_id)
                .collect(),
            Node::Set(n) => n.items.iter().filter_map(|(_, v)| v.as_ref_id()).collect(),
        }
    }
}

/// refId to structure, with reference counts and the set awaiting garbage collection.
#[derive(Debug, Clone, Default)]
pub(crate) struct Tree {
    pub nodes: HashMap<u32, Node>,
    pub counts: HashMap<u32, i64>,
    deleted: Vec<u32>,
    deleted_set: HashSet<u32>,
}

impl Tree {
    pub(crate) fn has(&self, id: u32) -> bool {
        self.nodes.contains_key(&id)
    }

    /// `ReferenceTracker.addRef`: a structure now exists under `id`; its count rises when
    /// `increment` and a pending collection of it is called off.
    pub(crate) fn add_ref(&mut self, id: u32, increment: bool) {
        if increment {
            *self.counts.entry(id).or_insert(0) += 1;
        }
        self.deleted_set.remove(&id);
    }

    /// `ReferenceTracker.removeRef`. `false` = the refId was unknown or already at zero (the JS
    /// logs a warning and does nothing).
    pub(crate) fn remove_ref(&mut self, id: u32) -> bool {
        match self.counts.get_mut(&id) {
            None => false,
            Some(c) if *c == 0 => false,
            Some(c) => {
                *c -= 1;
                if *c <= 0 && self.deleted_set.insert(id) {
                    self.deleted.push(id);
                }
                true
            }
        }
    }

    /// `garbageCollectDeletedRefs`: structures whose count reached zero are dropped together with
    /// the children only they held. Returns the refIds that went away.
    pub(crate) fn collect_garbage(&mut self) -> Vec<u32> {
        let mut gone = Vec::new();
        let mut i = 0;
        while i < self.deleted.len() {
            let id = self.deleted[i];
            i += 1;
            if !self.deleted_set.contains(&id) {
                continue; // called off by an addRef after it was queued
            }
            if self.counts.get(&id).copied().unwrap_or(0) > 0 {
                continue;
            }
            let Some(node) = self.nodes.remove(&id) else {
                continue;
            };
            for c in node.child_refs() {
                if !self.deleted_set.contains(&c) {
                    self.remove_ref(c);
                }
            }
            self.counts.remove(&id);
            gone.push(id);
        }
        self.deleted.clear();
        self.deleted_set.clear();
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_map_keeps_js_map_order_and_survives_compaction() {
        let mut m: OrderedMap<u32> = OrderedMap::default();
        for i in 0..100 {
            m.insert(format!("k{i}"), i);
        }
        m.insert("k5".into(), 500); // an existing key keeps its place
        for i in 0..90 {
            assert!(m.remove(&format!("k{i}")).is_some());
        }
        assert!(m.remove("k0").is_none());
        m.insert("k0".into(), 7); // a re-added key goes to the end
        let order: Vec<_> = m.iter().map(|(k, v)| (k.clone(), *v)).collect();
        assert_eq!(order.len(), 11);
        assert_eq!(order[0], ("k90".to_owned(), 90));
        assert_eq!(order[10], ("k0".to_owned(), 7));
        assert_eq!(m.get("k95"), Some(&95));
        m.clear();
        assert!(m.iter().next().is_none() && m.get("k95").is_none());
    }

    #[test]
    fn refcounts_follow_the_reference_tracker() {
        let mut t = Tree::default();
        t.nodes.insert(
            1,
            Node::Array(ArrayNode {
                child: Child::Prim(super::super::types::Prim::String),
                role: Role::None,
                items: vec![],
                needs_compaction: false,
            }),
        );
        t.add_ref(1, true);
        assert!(t.remove_ref(1));
        assert!(
            !t.remove_ref(1),
            "already at zero: a warning in JS, nothing here"
        );
        assert!(!t.remove_ref(99), "unknown refId");
        // called off before the collection runs
        t.add_ref(1, true);
        assert!(t.collect_garbage().is_empty());
        assert!(t.has(1));
        assert!(t.remove_ref(1));
        assert_eq!(t.collect_garbage(), [1]);
        assert!(!t.has(1));
    }
}
