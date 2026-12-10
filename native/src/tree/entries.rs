//! The tree's entries by handle (`NodeKey`), with the handle of each id: children, parents,
//! the document order, the layout tree and the text engine name nodes by handle, and an id
//! is hashed only where one comes in (an event, a mutation, the app).
use super::*;
pub(crate) use crate::protocol::NodeKey;

pub struct Entries {
    /// Boxed: a table of whole entries is half empty after it grows (hundreds of bytes per
    /// empty slot), one of pointers a few bytes.
    map: HashMap<NodeKey, Box<Entry>>,
    keys: HashMap<Box<str>, NodeKey>,
    /// The next handle `allocate` tries.
    next: u32,
    /// Whether `next` went past the last handle and back to 1: every handle from `next` on
    /// was never given out until then.
    wrapped: bool,
}

/// What finds an entry: its handle or its node's id.
pub trait EntryKey: Sized {
    fn key_in(self, entries: &Entries) -> Option<NodeKey>;

    /// The handle, and whether finding it took it out of the ids already (found by an id).
    fn take_from(self, entries: &mut Entries) -> Option<(NodeKey, bool)> {
        self.key_in(entries).map(|key| (key, false))
    }
}

impl EntryKey for NodeKey {
    #[inline]
    fn key_in(self, _: &Entries) -> Option<NodeKey> {
        Some(self)
    }
}

impl EntryKey for &NodeKey {
    #[inline]
    fn key_in(self, _: &Entries) -> Option<NodeKey> {
        Some(*self)
    }
}

impl EntryKey for &str {
    #[inline]
    fn key_in(self, entries: &Entries) -> Option<NodeKey> {
        entries.keys.get(self).copied()
    }

    fn take_from(self, entries: &mut Entries) -> Option<(NodeKey, bool)> {
        entries.keys.remove(self).map(|key| (key, true))
    }
}

impl EntryKey for &String {
    #[inline]
    fn key_in(self, entries: &Entries) -> Option<NodeKey> {
        self.as_str().key_in(entries)
    }

    fn take_from(self, entries: &mut Entries) -> Option<(NodeKey, bool)> {
        self.as_str().take_from(entries)
    }
}

impl EntryKey for &&str {
    #[inline]
    fn key_in(self, entries: &Entries) -> Option<NodeKey> {
        (*self).key_in(entries)
    }

    fn take_from(self, entries: &mut Entries) -> Option<(NodeKey, bool)> {
        (*self).take_from(entries)
    }
}

impl EntryKey for &&String {
    #[inline]
    fn key_in(self, entries: &Entries) -> Option<NodeKey> {
        self.as_str().key_in(entries)
    }

    fn take_from(self, entries: &mut Entries) -> Option<(NodeKey, bool)> {
        self.as_str().take_from(entries)
    }
}

impl Default for Entries {
    fn default() -> Self {
        Self::with_capacity(0, 1, false)
    }
}

impl Entries {
    fn with_capacity(capacity: usize, next: u32, wrapped: bool) -> Self {
        Self {
            map: HashMap::with_capacity_and_hasher(capacity, Default::default()),
            keys: HashMap::with_capacity_and_hasher(capacity, Default::default()),
            next,
            wrapped,
        }
    }

    /// No entries, with room for `capacity`, going on from these handles (`allocate` is told
    /// which of these entries' it must skip while a whole update moves them over).
    pub(crate) fn emptied(&self, capacity: usize) -> Self {
        Self::with_capacity(capacity, self.next, self.wrapped)
    }

    /// A handle no entry holds and `held` does not name, for a node coming into the tree.
    pub(crate) fn allocate(&mut self, held: impl Fn(NodeKey) -> bool) -> NodeKey {
        loop {
            let key = NodeKey(self.next);
            if self.next >= NodeKey::MAX {
                self.next = 1;
                self.wrapped = true;
            } else {
                self.next += 1;
            }
            if !self.wrapped || !(self.map.contains_key(&key) || held(key)) {
                return key;
            }
        }
    }

    /// Where `allocate` goes on from.
    #[cfg(test)]
    pub(crate) fn set_next(&mut self, next: u32, wrapped: bool) {
        self.next = next;
        self.wrapped = wrapped;
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// The handle of the node with this id.
    #[inline]
    pub fn key(&self, id: &str) -> Option<NodeKey> {
        self.keys.get(id).copied()
    }

    /// The id of the node with this handle; it must be in the tree.
    #[inline]
    pub fn id(&self, key: NodeKey) -> &str {
        &self.map[&key].node.id
    }

    /// The id of `entry`'s parent.
    #[inline]
    pub fn parent_of(&self, entry: &Entry) -> Option<&str> {
        entry.parent.map(|parent| self.id(parent))
    }

    /// The id of `entry`'s parent, owned.
    pub fn parent_id(&self, entry: &Entry) -> Option<String> {
        self.parent_of(entry).map(str::to_string)
    }

    /// The ids of `entry`'s children.
    pub fn child_ids<'a>(&'a self, entry: &'a Entry) -> impl Iterator<Item = &'a str> + 'a {
        entry.children.iter().map(|&child| self.id(child))
    }

    #[inline]
    pub fn get<K: EntryKey>(&self, key: K) -> Option<&Entry> {
        self.map.get(&key.key_in(self)?).map(|entry| &**entry)
    }

    #[inline]
    pub fn get_mut<K: EntryKey>(&mut self, key: K) -> Option<&mut Entry> {
        let key = key.key_in(self)?;
        self.map.get_mut(&key).map(|entry| &mut **entry)
    }

    #[inline]
    pub fn contains_key<K: EntryKey>(&self, key: K) -> bool {
        key.key_in(self)
            .is_some_and(|key| self.map.contains_key(&key))
    }

    /// Puts `entry` in under its node's handle and id, returning the one it replaces.
    pub(crate) fn insert(&mut self, entry: Entry) -> Option<Entry> {
        let key = entry.node.key;
        match self.keys.get_mut(entry.node.id.as_str()) {
            Some(slot) => *slot = key,
            None => {
                self.keys.insert(entry.node.id.as_str().into(), key);
            }
        }
        self.map.insert(key, Box::new(entry)).map(|entry| *entry)
    }

    /// `insert` for a node whose id no entry has: listed with one lookup.
    pub(crate) fn insert_new(&mut self, entry: Entry) {
        let key = entry.node.key;
        self.keys.insert(entry.node.id.as_str().into(), key);
        self.map.insert(key, Box::new(entry));
    }

    /// Room for `additional` more entries, so a mass create grows the tables once.
    pub(crate) fn reserve(&mut self, additional: usize) {
        self.map.reserve(additional);
        self.keys.reserve(additional);
    }

    /// Takes an entry out to be put back (`insert`) under the same handle and id, which stay
    /// listed meanwhile.
    pub(crate) fn take<K: EntryKey>(&mut self, key: K) -> Option<Entry> {
        let key = key.key_in(self)?;
        self.map.remove(&key).map(|entry| *entry)
    }

    /// Takes an entry out for good, still boxed: a removed subtree's entries are not moved.
    pub(crate) fn remove<K: EntryKey>(&mut self, key: K) -> Option<Box<Entry>> {
        let (key, unlisted) = key.take_from(self)?;
        let entry = self.map.remove(&key)?;
        if !unlisted {
            self.keys.remove(entry.node.id.as_str());
        }
        Some(entry)
    }

    /// Takes the entries of `keys` out for good, still boxed. Most of the tables going (a page
    /// replaced): they are built again from what stays, without hashing the ids that go.
    #[expect(clippy::vec_box, reason = "removed entries are not moved")]
    pub(crate) fn remove_all(&mut self, keys: &HashSet<NodeKey>) -> Vec<Box<Entry>> {
        if keys.len() * 2 <= self.map.len() {
            return keys.iter().filter_map(|&key| self.remove(key)).collect();
        }
        let staying = self.map.len().saturating_sub(keys.len());
        let mut removed = Vec::with_capacity(keys.len());
        let mut map = HashMap::with_capacity_and_hasher(staying, Default::default());
        for (key, entry) in std::mem::take(&mut self.map) {
            if keys.contains(&key) {
                removed.push(entry);
            } else {
                map.insert(key, entry);
            }
        }
        self.map = map;
        let mut ids = HashMap::with_capacity_and_hasher(staying, Default::default());
        for (id, key) in std::mem::take(&mut self.keys) {
            if !keys.contains(&key) {
                ids.insert(id, key);
            }
        }
        self.keys = ids;
        removed
    }

    pub fn values(&self) -> impl Iterator<Item = &Entry> {
        self.map.values().map(|entry| &**entry)
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut Entry> {
        self.map.values_mut().map(|entry| &mut **entry)
    }

    /// Every entry with its node's id.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &Entry)> {
        self.map.values().map(|entry| (&entry.node.id, &**entry))
    }

    /// Every node's id.
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.map.values().map(|entry| &entry.node.id)
    }
}

type KeyedMut<'a> = fn((&'a NodeKey, &'a mut Box<Entry>)) -> (NodeKey, &'a mut Entry);

/// Every entry with its handle, for writing.
impl<'a> IntoIterator for &'a mut Entries {
    type Item = (NodeKey, &'a mut Entry);
    type IntoIter =
        std::iter::Map<std::collections::hash_map::IterMut<'a, NodeKey, Box<Entry>>, KeyedMut<'a>>;
    fn into_iter(self) -> Self::IntoIter {
        self.map.iter_mut().map(|(key, entry)| (*key, &mut **entry))
    }
}

impl<K: EntryKey> std::ops::Index<K> for Entries {
    type Output = Entry;
    #[inline]
    fn index(&self, key: K) -> &Entry {
        self.get(key).expect("no entry for the node")
    }
}

impl<K: EntryKey> std::ops::IndexMut<K> for Entries {
    #[inline]
    fn index_mut(&mut self, key: K) -> &mut Entry {
        self.get_mut(key).expect("no entry for the node")
    }
}
