//! `Style`: a node's typed style, shared between the nodes that have it.
use crate::{AnyKey, HOST_KEY_COUNT, HostKey, STYLE_KEY_COUNT, Shared, StyleKey, StyleValue};
use std::{
    borrow::Cow,
    fmt,
    hash::{Hash, Hasher},
    sync::atomic::{AtomicBool, Ordering},
};

/// The words of a set with the bits under `count` set.
const fn bits_below(count: usize) -> [u64; 4] {
    let mut words = [0u64; 4];
    let mut word = 0;
    while word < 4 {
        let low = word * 64;
        words[word] = if count >= low + 64 {
            u64::MAX
        } else if count <= low {
            0
        } else {
            (1u64 << (count - low)) - 1
        };
        word += 1;
    }
    words
}

/// The schema keys' bits; host keys sit above them, at `STYLE_KEY_COUNT + HostKey`.
const SCHEMA_BITS: [u64; 4] = bits_below(STYLE_KEY_COUNT);

/// The host keys' bits.
const HOST_BITS: [u64; 4] = {
    let all = bits_below(STYLE_KEY_COUNT + HOST_KEY_COUNT);
    [
        all[0] & !SCHEMA_BITS[0],
        all[1] & !SCHEMA_BITS[1],
        all[2] & !SCHEMA_BITS[2],
        all[3] & !SCHEMA_BITS[3],
    ]
};

/// The bit no key has, which a style whose colours read `currentcolor` sets
/// (`Style::reads_current_color`): the set's last, above every key's, so it ranks no value.
const CURRENT_BIT: usize = 255;
const _: () = assert!(
    STYLE_KEY_COUNT + HOST_KEY_COUNT <= CURRENT_BIT,
    "CURRENT_BIT is no key's"
);

/// A set of style keys: one bit per key, in schema order, host keys after the schema's.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct KeySet([u64; 4]);

impl KeySet {
    pub const EMPTY: KeySet = KeySet([0; 4]);

    #[inline]
    pub const fn contains(&self, key: StyleKey) -> bool {
        self.has(key as usize)
    }

    #[inline]
    pub fn insert(&mut self, key: StyleKey) {
        self.put(key as usize);
    }

    #[inline]
    pub fn remove(&mut self, key: StyleKey) {
        self.take(key as usize);
    }

    /// Whether the set holds host key `key`.
    #[inline]
    pub const fn contains_host(&self, key: HostKey) -> bool {
        self.has(key.index())
    }

    #[inline]
    const fn has(&self, index: usize) -> bool {
        self.0[index >> 6] & (1 << (index & 63)) != 0
    }

    #[inline]
    fn put(&mut self, index: usize) {
        self.0[index >> 6] |= 1 << (index & 63);
    }

    #[inline]
    fn take(&mut self, index: usize) {
        self.0[index >> 6] &= !(1 << (index & 63));
    }

    /// How many keys the set holds, host keys too.
    #[inline]
    pub const fn len(&self) -> usize {
        (self.0[0].count_ones()
            + self.0[1].count_ones()
            + self.0[2].count_ones()
            + (self.0[3] & !(1 << (CURRENT_BIT & 63))).count_ones()) as usize
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.0[0] | self.0[1] | self.0[2] | self.0[3] == 0
    }

    #[inline]
    pub fn union(self, other: KeySet) -> KeySet {
        KeySet(std::array::from_fn(|word| self.0[word] | other.0[word]))
    }

    #[inline]
    pub fn intersects(self, other: KeySet) -> bool {
        (0..4).any(|word| self.0[word] & other.0[word] & (SCHEMA_BITS[word] | HOST_BITS[word]) != 0)
    }

    /// The schema keys, in schema order.
    pub fn iter(self) -> impl Iterator<Item = StyleKey> + Clone {
        self.schema().indexes().filter_map(StyleKey::from_index)
    }

    /// The host keys, in `HostKey` order.
    pub fn host(self) -> impl Iterator<Item = HostKey> + Clone {
        self.hosts().indexes().filter_map(HostKey::from_index)
    }

    /// Whether the set holds a host key.
    #[inline]
    pub fn has_host(&self) -> bool {
        !self.hosts().is_empty()
    }

    #[inline]
    fn schema(self) -> KeySet {
        KeySet(std::array::from_fn(|word| self.0[word] & SCHEMA_BITS[word]))
    }

    #[inline]
    fn hosts(self) -> KeySet {
        KeySet(std::array::from_fn(|word| self.0[word] & HOST_BITS[word]))
    }

    /// The set bits' indexes, ascending: schema keys, then host keys, then `CURRENT_BIT` (whose
    /// value a style's lookup finds none of: it ranks after every value).
    fn indexes(self) -> impl Iterator<Item = usize> + Clone {
        (0..4).flat_map(move |word| {
            let mut bits = self.0[word];
            std::iter::from_fn(move || {
                if bits == 0 {
                    return None;
                }
                let bit = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                Some(word * 64 + bit)
            })
        })
    }

    /// How many keys of the set come before index `index`.
    #[inline]
    fn rank(&self, index: usize) -> usize {
        let word = index >> 6;
        let below = self.0[word] & ((1u64 << (index & 63)) - 1);
        let mut rank = below.count_ones() as usize;
        for earlier in &self.0[..word] {
            rank += earlier.count_ones() as usize;
        }
        rank
    }
}

impl FromIterator<StyleKey> for KeySet {
    fn from_iter<I: IntoIterator<Item = StyleKey>>(iter: I) -> Self {
        let mut set = KeySet::EMPTY;
        for key in iter {
            set.insert(key);
        }
        set
    }
}

impl fmt::Debug for KeySet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set()
            .entries(
                self.iter()
                    .map(StyleKey::name)
                    .chain(self.host().map(HostKey::name)),
            )
            .finish()
    }
}

/// A style's keys and values: the values in key order, one per key of the set. A key's value is
/// found by its bit's rank in the set (`base` holds the count before each 64-key word), so a lookup
/// is a bit test, a popcount and an index: no search, no hashing, and an absent key costs the test.
/// Host keys rank above every schema key: their values are the tail.
pub struct StyleData {
    keys: KeySet,
    base: [u8; 4],
    /// `Style::is_checked`: in the padding after `base`, so it costs no space.
    checked: AtomicBool,
    values: Cow<'static, [StyleValue]>,
}

impl StyleData {
    /// A static style's data: `keys` in schema order (strictly increasing), `values` one per key.
    /// `const`: a macro writes `static DATA: StyleData = StyleData::new(&[…], &VALUES);` and
    /// `Style::from_static(&DATA)`.
    pub const fn new(keys: &[StyleKey], values: &'static [StyleValue]) -> StyleData {
        Self::with_host(keys, &[], values)
    }

    /// `new` with host keys (`HostKey` order, strictly increasing): `values` holds the schema keys'
    /// values, then the host keys'.
    pub const fn with_host(
        keys: &[StyleKey],
        host: &[HostKey],
        values: &'static [StyleValue],
    ) -> StyleData {
        assert!(keys.len() + host.len() == values.len(), "one value per key");
        let mut set = [0u64; 4];
        let mut index = 0;
        while index < keys.len() {
            let key = keys[index] as usize;
            assert!(
                index == 0 || (keys[index - 1] as usize) < key,
                "keys must be in schema order, each once"
            );
            set[key >> 6] |= 1 << (key & 63);
            index += 1;
        }
        index = 0;
        while index < host.len() {
            let key = host[index].index();
            assert!(
                index == 0 || host[index - 1].index() < key,
                "host keys must be in order, each once"
            );
            set[key >> 6] |= 1 << (key & 63);
            index += 1;
        }
        let keys = KeySet(set);
        StyleData {
            keys,
            base: bases(&keys),
            checked: AtomicBool::new(false),
            values: Cow::Borrowed(values),
        }
    }

    fn owned(keys: KeySet, values: Vec<StyleValue>) -> StyleData {
        debug_assert_eq!(keys.len(), values.len());
        StyleData {
            keys,
            base: bases(&keys),
            checked: AtomicBool::new(false),
            values: Cow::Owned(values),
        }
    }

    /// How many values belong to schema keys (the host keys' follow).
    #[inline]
    fn schema_len(&self) -> usize {
        self.keys.schema().len()
    }
}

const fn bases(keys: &KeySet) -> [u8; 4] {
    let words = keys.0;
    let a = words[0].count_ones() as u8;
    let b = a + words[1].count_ones() as u8;
    let c = b + words[2].count_ones() as u8;
    [0, a, b, c]
}

impl Clone for StyleData {
    /// A copy, to be written: not checked.
    fn clone(&self) -> Self {
        StyleData {
            keys: self.keys,
            base: self.base,
            checked: AtomicBool::new(false),
            values: self.values.clone(),
        }
    }
}

static EMPTY_DATA: StyleData = StyleData::new(&[], &[]);

/// A node's style: typed values by `StyleKey`, in one shared pointer (8 bytes).
///
/// Equal styles can share one allocation (clones are a count, equality checks the pointer first);
/// a write copies a shared style first (`make_mut`). A lookup is a bit test, a popcount and an
/// index; an absent key, the common case, is the bit test alone. Static styles (`from_static`)
/// are never counted or freed.
///
/// It also holds host keys (`HostKey`: `inline`, `content`, `overflowX`, …), which TSX style
/// objects have and native does not: the runtime resolves them (`crate::host`) and `without_host`
/// leaves them out of what native gets. `iter`, `keys().iter()` and `get` see schema keys only;
/// `len`, equality, hashing, `merge` and `overlay` take host keys too.
#[derive(Clone)]
pub struct Style(Shared<StyleData>);

impl Style {
    /// The empty style (no allocation).
    pub const EMPTY: Style = Style(Shared::from_static(&EMPTY_DATA));

    /// The empty style.
    pub const fn new() -> Self {
        Self::EMPTY
    }

    /// A static style (`StyleData::new`): `const`, never counted.
    pub const fn from_static(data: &'static StyleData) -> Self {
        Style(Shared::from_static(data))
    }

    /// A style of `entries`; a later entry of a key replaces an earlier one.
    pub fn from_entries(entries: impl IntoIterator<Item = (StyleKey, StyleValue)>) -> Self {
        let mut slots: Vec<Option<StyleValue>> = Vec::new();
        let mut keys = KeySet::EMPTY;
        for (key, value) in entries {
            let value = value.coerce(key);
            if slots.len() <= key as usize {
                slots.resize(key as usize + 1, None);
            }
            keys.insert(key);
            slots[key as usize] = Some(value);
        }
        if keys.is_empty() {
            return Style::EMPTY;
        }
        Style(Shared::new(StyleData::owned(
            keys,
            slots.into_iter().flatten().collect(),
        )))
    }

    /// A style of typed `entries`, any order, a later entry of a key winning (no coercion).
    pub(crate) fn from_entries_typed(entries: Vec<(StyleKey, StyleValue)>) -> Self {
        let mut slots: Vec<Option<StyleValue>> = vec![None; crate::STYLE_KEY_COUNT];
        for (key, value) in entries {
            slots[key as usize] = Some(value);
        }
        Style::from_sorted(
            slots
                .into_iter()
                .enumerate()
                .filter_map(|(index, value)| Some((StyleKey::from_index(index)?, value?)))
                .collect(),
        )
    }

    /// A style of typed `entries` in key order, each key once (no coercion).
    pub(crate) fn from_sorted(entries: Vec<(StyleKey, StyleValue)>) -> Self {
        Style::from_parts(entries, Vec::new())
    }

    /// A style of typed schema entries in key order and host entries in `HostKey` order, each key
    /// once (no coercion).
    pub(crate) fn from_parts(
        entries: Vec<(StyleKey, StyleValue)>,
        host: Vec<(HostKey, StyleValue)>,
    ) -> Self {
        if entries.is_empty() && host.is_empty() {
            return Style::EMPTY;
        }
        debug_assert!(entries.windows(2).all(|pair| pair[0].0 < pair[1].0));
        debug_assert!(host.windows(2).all(|pair| pair[0].0 < pair[1].0));
        let mut keys: KeySet = entries.iter().map(|(key, _)| *key).collect();
        for (key, _) in &host {
            keys.put(key.index());
        }
        let values = if host.is_empty() {
            // Collected in place, in the entries' allocation.
            entries.into_iter().map(|(_, value)| value).collect()
        } else {
            entries
                .into_iter()
                .map(|(_, value)| value)
                .chain(host.into_iter().map(|(_, value)| value))
                .collect()
        };
        Style(Shared::new(StyleData::owned(keys, values)))
    }

    #[inline]
    fn data(&self) -> &StyleData {
        self.0.get()
    }

    /// The value at bit `index` (a schema key's, or a host key's above them).
    #[inline]
    fn value_at(&self, index: usize) -> Option<&StyleValue> {
        let data = self.data();
        let word = data.keys.0[index >> 6];
        // The absent case is this test alone: the rank's shifts come after it.
        if (word >> (index & 63)) & 1 == 0 {
            return None;
        }
        // The keys under `index` in its word: its bit and those above shifted out.
        let below = (word << (63 - (index & 63)) << 1).count_ones() as usize;
        data.values.get(usize::from(data.base[index >> 6]) + below)
    }

    /// The value of `key`, if the style sets it.
    #[inline]
    pub fn get(&self, key: StyleKey) -> Option<&StyleValue> {
        self.value_at(key as usize)
    }

    /// The value of host key `key`, if the style sets it.
    #[inline]
    pub fn get_host(&self, key: HostKey) -> Option<&StyleValue> {
        self.value_at(key.index())
    }

    /// Whether the style sets `key`.
    #[inline]
    pub fn contains(&self, key: StyleKey) -> bool {
        self.data().keys.contains(key)
    }

    /// Whether the style sets host key `key`.
    #[inline]
    pub fn contains_host(&self, key: HostKey) -> bool {
        self.data().keys.contains_host(key)
    }

    /// Whether the style sets any host key (nested styles not looked at).
    #[inline]
    pub fn has_host(&self) -> bool {
        self.data().keys.has_host()
    }

    /// The keys the style sets, host keys too (`KeySet::host`).
    #[inline]
    pub fn keys(&self) -> KeySet {
        self.data().keys
    }

    /// Whether a colour of the style reads `currentcolor` where it is painted, beyond a plain
    /// `currentColor` foreground or drop shadow (`theme::resolve_current_color`): noted by what
    /// parsed the colour (`theme::resolve_theme_style`) and kept by the styles made from this one.
    #[inline]
    pub fn reads_current_color(&self) -> bool {
        self.data().keys.has(CURRENT_BIT)
    }

    /// The style, noted as one whose colours read `currentcolor` (in its key set, so copies,
    /// merges and equality carry it as they carry its keys).
    #[must_use]
    pub(crate) fn marked_current(mut self) -> Style {
        if !self.reads_current_color() {
            self.data_mut().keys.put(CURRENT_BIT);
        }
        self
    }

    /// Whether the style's holder marked it checked (`mark_checked`; native's validation, once per
    /// allocation). A mark on the allocation, not a list beside it: it goes with the style, and a
    /// write to the style clears it.
    #[inline]
    pub fn is_checked(&self) -> bool {
        self.data().checked.load(Ordering::Relaxed)
    }

    /// Marks the style checked (`is_checked`).
    #[inline]
    pub fn mark_checked(&self) {
        self.data().checked.store(true, Ordering::Relaxed);
    }

    /// The data to write, copied first when shared: no longer checked.
    fn data_mut(&mut self) -> &mut StyleData {
        let data = self.0.make_mut();
        *data.checked.get_mut() = false;
        data
    }

    /// The style, noted as `from` is (`reads_current_color`): one made from `from`'s values.
    #[must_use]
    pub fn current_of(self, from: &Style) -> Style {
        if from.reads_current_color() {
            self.marked_current()
        } else {
            self
        }
    }

    /// How many keys the style sets, host keys too.
    #[inline]
    pub fn len(&self) -> usize {
        self.data().values.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.data().values.is_empty()
    }

    /// Schema keys and values, in schema order.
    pub fn iter(&self) -> impl Iterator<Item = (StyleKey, &StyleValue)> + '_ {
        let data = self.data();
        data.keys
            .iter()
            .zip(data.values[..data.schema_len()].iter())
    }

    /// Host keys and values, in `HostKey` order.
    pub fn host_iter(&self) -> impl Iterator<Item = (HostKey, &StyleValue)> + '_ {
        let data = self.data();
        data.keys
            .host()
            .zip(data.values[data.schema_len()..].iter())
    }

    /// Sets `key` (a string becomes the key's typed value: `"50%"`, `"primary"`, an enum name).
    /// Writes in place when no other handle shares the style; a value already there keeps its slot.
    pub fn set(&mut self, key: StyleKey, value: impl Into<StyleValue>) {
        self.put_at(key as usize, value.into().coerce(key));
    }

    /// `set` without its coercion: `value` is held as it is (a reader's typed value, a string kept
    /// because its typed form would write other text).
    pub fn set_typed(&mut self, key: StyleKey, value: StyleValue) {
        self.put_at(key as usize, value);
    }

    /// Sets host key `key`, its value as given.
    pub fn set_host(&mut self, key: HostKey, value: impl Into<StyleValue>) {
        self.put_at(key.index(), value.into());
    }

    /// Sets a schema or host key by `AnyKey` (what `style!` writes).
    pub fn set_any(&mut self, key: AnyKey, value: impl Into<StyleValue>) {
        match key {
            AnyKey::Style(key) => self.set(key, value),
            AnyKey::Host(key) => self.set_host(key, value),
        }
    }

    /// Sets a schema or host key to a typed value (no coercion).
    pub(crate) fn put(&mut self, key: impl Into<AnyKey>, value: StyleValue) {
        self.put_at(key.into().index(), value);
    }

    fn put_at(&mut self, index: usize, value: StyleValue) {
        let data = self.data_mut();
        let rank = data.keys.rank(index);
        let values = data.values.to_mut();
        if data.keys.has(index) {
            values[rank] = value;
        } else {
            values.insert(rank, value);
            data.keys.put(index);
            data.base = bases(&data.keys);
        }
    }

    /// A style of typed `entries` in any order, a later entry of a key winning, held as they are
    /// (no coercion).
    pub fn from_typed(mut entries: Vec<(StyleKey, StyleValue)>) -> Self {
        entries.reverse();
        entries.sort_by_key(|(key, _)| *key);
        entries.dedup_by_key(|(key, _)| *key);
        Style::from_sorted(entries)
    }

    /// The address of the style's data: the same for every handle of one allocation, as long as
    /// one lives (a cache keyed by it holds a handle).
    #[inline]
    pub fn as_ptr(&self) -> *const StyleData {
        self.0.get()
    }

    /// How many handles share the style's allocation (`usize::MAX` for a static style).
    #[inline]
    pub fn strong_count(this: &Self) -> usize {
        Shared::strong_count(&this.0)
    }

    /// `set`, by value: `Style::new().with(StyleKey::Padding, 20)`.
    #[must_use]
    pub fn with(mut self, key: StyleKey, value: impl Into<StyleValue>) -> Self {
        self.set(key, value);
        self
    }

    /// `set_host`, by value.
    #[must_use]
    pub fn with_host(mut self, key: HostKey, value: impl Into<StyleValue>) -> Self {
        self.set_host(key, value);
        self
    }

    /// Removes `key`, returning its value.
    pub fn remove(&mut self, key: StyleKey) -> Option<StyleValue> {
        self.remove_at(key as usize)
    }

    /// Removes host key `key`, returning its value.
    pub fn remove_host(&mut self, key: HostKey) -> Option<StyleValue> {
        self.remove_at(key.index())
    }

    /// Removes a schema or host key, returning its value.
    pub fn remove_any(&mut self, key: AnyKey) -> Option<StyleValue> {
        self.remove_at(key.index())
    }

    fn remove_at(&mut self, index: usize) -> Option<StyleValue> {
        if !self.data().keys.has(index) {
            return None;
        }
        let data = self.data_mut();
        let rank = data.keys.rank(index);
        let value = data.values.to_mut().remove(rank);
        data.keys.take(index);
        data.base = bases(&data.keys);
        Some(value)
    }

    /// The style without host keys, in it and in its nested styles: what native gets once the
    /// runtime resolved them. A style with none comes back as itself (the same allocation).
    #[must_use]
    pub fn without_host(&self) -> Style {
        let nested =
            |value: &StyleValue| matches!(value, StyleValue::Style(inner) if inner.holds_host());
        if !self.has_host() && !self.iter().any(|(_, value)| nested(value)) {
            return self.clone();
        }
        Style::from_sorted(
            self.iter()
                .map(|(key, value)| match value {
                    StyleValue::Style(inner) if nested(value) => {
                        (key, StyleValue::Style(inner.without_host()))
                    }
                    _ => (key, value.clone()),
                })
                .collect(),
        )
        .current_of(self)
    }

    /// Whether the style or a nested one sets a host key.
    fn holds_host(&self) -> bool {
        self.has_host()
            || self
                .iter()
                .any(|(_, value)| matches!(value, StyleValue::Style(inner) if inner.holds_host()))
    }

    /// This style's schema keys with `from`'s host keys (none when `from` has none).
    #[must_use]
    pub(crate) fn with_host_of(self, from: &Style) -> Style {
        if !self.has_host() && !from.has_host() {
            return self;
        }
        self.with_host_entries(
            from.host_iter()
                .map(|(key, value)| (key, value.clone()))
                .collect(),
        )
    }

    /// This style's schema keys with the host entries `host` (in `HostKey` order) as its host keys.
    #[must_use]
    pub(crate) fn with_host_entries(self, host: Vec<(HostKey, StyleValue)>) -> Style {
        if host.is_empty() && !self.has_host() {
            return self;
        }
        Style::from_parts(
            self.iter()
                .map(|(key, value)| (key, value.clone()))
                .collect(),
            host,
        )
        .current_of(&self)
    }

    /// `over` applied over this style, as a later CSS rule over an earlier one: its keys win, and
    /// nested styles (`hover`, `dark`, …) merge key by key.
    #[must_use]
    pub fn merge(&self, over: &Style) -> Style {
        if over.is_empty() || Style::ptr_eq(self, over) {
            return self.clone();
        }
        if self.is_empty() {
            return over.clone();
        }
        let keys = self.keys().union(over.keys());
        let mut values = Vec::with_capacity(keys.len());
        for index in keys.indexes() {
            let value = match (self.value_at(index), over.value_at(index)) {
                (Some(StyleValue::Style(under)), Some(StyleValue::Style(top))) => {
                    StyleValue::Style(under.merge(top))
                }
                (_, Some(top)) => top.clone(),
                (Some(under), None) => under.clone(),
                (None, None) => continue,
            };
            values.push(value);
        }
        Style(Shared::new(StyleData::owned(keys, values)))
    }

    /// `over`'s keys replace this style's whole (nested styles too, as `{ ...a, ...b }`).
    #[must_use]
    pub fn overlay(&self, over: &Style) -> Style {
        if over.is_empty() {
            return self.clone();
        }
        if self.is_empty() {
            return over.clone();
        }
        let keys = self.keys().union(over.keys());
        let values = keys
            .indexes()
            .filter_map(|index| {
                over.value_at(index)
                    .or_else(|| self.value_at(index))
                    .cloned()
            })
            .collect();
        Style(Shared::new(StyleData::owned(keys, values)))
    }

    /// Whether both are the same allocation (then equal without comparing).
    #[inline]
    pub fn ptr_eq(a: &Style, b: &Style) -> bool {
        Shared::ptr_eq(&a.0, &b.0)
    }

    /// Whether this handle is the style's only one (a static style never is): an interner drops
    /// what only it holds.
    #[inline]
    pub(crate) fn is_unique(&self) -> bool {
        self.0.is_unique()
    }

    /// The style with the schema keys `keep` says to, others dropped; host keys stay. It stays
    /// noted (`reads_current_color`) while a value it keeps reads `currentcolor`.
    #[must_use]
    pub fn filter(&self, mut keep: impl FnMut(StyleKey, &StyleValue) -> bool) -> Style {
        let kept = Style::from_entries(
            self.iter()
                .filter(|(key, value)| keep(*key, value))
                .map(|(key, value)| (key, value.clone())),
        )
        .with_host_of(self);
        if self.reads_current_color()
            && kept
                .iter()
                .any(|(key, value)| crate::theme::reads_current(key, value))
        {
            kept.marked_current()
        } else {
            kept
        }
    }
}

impl Default for Style {
    fn default() -> Self {
        Style::EMPTY
    }
}

impl PartialEq for Style {
    fn eq(&self, other: &Self) -> bool {
        Style::ptr_eq(self, other) || {
            let (a, b) = (self.data(), other.data());
            a.keys == b.keys && a.values == b.values
        }
    }
}

impl Hash for Style {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let data = self.data();
        data.keys.hash(state);
        data.values.hash(state);
    }
}

impl fmt::Debug for Style {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map()
            .entries(self.iter().map(|(key, value)| (key.name(), value)))
            .entries(self.host_iter().map(|(key, value)| (key.name(), value)))
            .finish()
    }
}

impl<const N: usize> From<[(StyleKey, StyleValue); N]> for Style {
    fn from(entries: [(StyleKey, StyleValue); N]) -> Self {
        Style::from_entries(entries)
    }
}

impl FromIterator<(StyleKey, StyleValue)> for Style {
    fn from_iter<I: IntoIterator<Item = (StyleKey, StyleValue)>>(iter: I) -> Self {
        Style::from_entries(iter)
    }
}

impl Extend<(StyleKey, StyleValue)> for Style {
    fn extend<I: IntoIterator<Item = (StyleKey, StyleValue)>>(&mut self, iter: I) {
        for (key, value) in iter {
            self.set(key, value);
        }
    }
}

const _: () = assert!(
    STYLE_KEY_COUNT + HOST_KEY_COUNT <= 256,
    "host keys sit above the schema's in a KeySet"
);
const _: () = assert!(std::mem::size_of::<Style>() == std::mem::size_of::<usize>());
#[cfg(target_pointer_width = "64")]
const _: () = assert!(
    std::mem::size_of::<StyleData>() == 64,
    "`checked` sits in padding"
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Unit;

    #[test]
    fn get_set_remove_keep_key_order() {
        let mut style = Style::new()
            .with(StyleKey::Opacity, 0.5)
            .with(StyleKey::Width, 20)
            .with(StyleKey::GroupActive, true);
        assert_eq!(style.get(StyleKey::Width), Some(&StyleValue::Number(20.0)));
        assert_eq!(style.get(StyleKey::Opacity), Some(&StyleValue::Number(0.5)));
        assert_eq!(
            style.get(StyleKey::GroupActive),
            Some(&StyleValue::Bool(true))
        );
        assert_eq!(style.get(StyleKey::Height), None);
        let keys: Vec<_> = style.iter().map(|(key, _)| key).collect();
        assert_eq!(
            keys,
            [StyleKey::Opacity, StyleKey::Width, StyleKey::GroupActive]
        );
        let shared = style.clone();
        style.set(StyleKey::Width, "50%");
        assert_eq!(
            style.get(StyleKey::Width),
            Some(&StyleValue::Length(50.0, Unit::Percent))
        );
        assert_eq!(shared.get(StyleKey::Width), Some(&StyleValue::Number(20.0)));
        assert_eq!(
            style.remove(StyleKey::Opacity),
            Some(StyleValue::Number(0.5))
        );
        assert_eq!(style.get(StyleKey::Opacity), None);
        assert_eq!(style.len(), 2);
        assert_eq!(style.remove(StyleKey::Opacity), None);
    }

    #[test]
    fn static_styles_build_in_consts() {
        static VALUES: [StyleValue; 2] = [StyleValue::Number(4.0), StyleValue::Bool(true)];
        static DATA: StyleData = StyleData::new(&[StyleKey::Padding, StyleKey::Group], &VALUES);
        static STYLE: Style = Style::from_static(&DATA);
        assert_eq!(STYLE.get(StyleKey::Padding), Some(&StyleValue::Number(4.0)));
        assert_eq!(STYLE.get(StyleKey::Group), Some(&StyleValue::Bool(true)));
        let mut copy = STYLE.clone();
        copy.set(StyleKey::Padding, 8);
        assert_eq!(STYLE.get(StyleKey::Padding), Some(&StyleValue::Number(4.0)));
        assert_eq!(
            copy,
            Style::new()
                .with(StyleKey::Padding, 8)
                .with(StyleKey::Group, true)
        );
    }

    #[test]
    fn merge_combines_nested_styles() {
        let base = Style::new().with(StyleKey::Width, 10).with(
            StyleKey::Hover,
            Style::new()
                .with(StyleKey::Opacity, 0.5)
                .with(StyleKey::Background, "#ff0000"),
        );
        let over = Style::new()
            .with(StyleKey::Height, 5)
            .with(StyleKey::Hover, Style::new().with(StyleKey::Opacity, 1));
        let merged = base.merge(&over);
        let hover = merged
            .get(StyleKey::Hover)
            .and_then(StyleValue::as_style)
            .unwrap();
        assert_eq!(hover.get(StyleKey::Opacity), Some(&StyleValue::Number(1.0)));
        assert!(hover.contains(StyleKey::Background));
        assert_eq!(merged.len(), 3);
        let overlaid = base.overlay(&over);
        let hover = overlaid
            .get(StyleKey::Hover)
            .and_then(StyleValue::as_style)
            .unwrap();
        assert!(!hover.contains(StyleKey::Background));
    }

    #[test]
    fn every_key_round_trips_through_the_rank_index() {
        let mut style = Style::new();
        for key in StyleKey::all() {
            style.set(key, StyleValue::Number(key as usize as f64));
        }
        for key in StyleKey::all() {
            assert_eq!(
                style.get(key),
                Some(&StyleValue::Number(key as usize as f64))
            );
        }
        for key in StyleKey::all().step_by(3) {
            style.remove(key);
        }
        for key in StyleKey::all() {
            let expected = (!(key as usize).is_multiple_of(3))
                .then(|| StyleValue::Number(key as usize as f64));
            assert_eq!(style.get(key), expected.as_ref(), "{}", key.name());
        }
    }

    #[test]
    fn the_current_color_note_is_no_key() {
        let plain = Style::new()
            .with(StyleKey::Width, 10)
            .with(StyleKey::Background, "#ff0000");
        let marked = plain.clone().marked_current();
        assert!(marked.reads_current_color() && !plain.reads_current_color());
        assert_eq!((marked.len(), marked.keys().len()), (2, 2));
        assert_eq!(
            marked.keys().iter().collect::<Vec<_>>(),
            plain.keys().iter().collect::<Vec<_>>()
        );
        assert!(
            !marked.has_host()
                && marked.host_iter().next().is_none()
                && marked.keys().host().next().is_none()
        );
        assert!(
            !Style::new()
                .with(StyleKey::Height, 1)
                .marked_current()
                .keys()
                .intersects(marked.keys())
        );
        assert_eq!(marked.get(StyleKey::Width), plain.get(StyleKey::Width));
        assert_ne!(
            marked, plain,
            "equality compares the key sets, the note with them"
        );
        let written = marked.clone().with(StyleKey::Height, 5);
        assert!(written.reads_current_color() && written.len() == 3);
        let merged = plain.merge(&marked);
        assert!(merged.reads_current_color() && merged.len() == 2);
        assert!(
            Style::new()
                .with(StyleKey::Opacity, 1)
                .overlay(&marked)
                .reads_current_color()
        );
        let mut removed = marked;
        removed.remove(StyleKey::Width);
        assert!(removed.reads_current_color() && removed.len() == 1);
    }

    #[cfg(feature = "json")]
    #[test]
    fn the_current_color_note_writes_no_json() {
        let plain = Style::new().with(StyleKey::Width, 10).with(
            StyleKey::Background,
            "color-mix(in srgb, currentcolor, red)",
        );
        assert_eq!(plain.clone().marked_current().to_json(), plain.to_json());
    }
}
