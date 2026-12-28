//! Interning: one shared allocation per distinct style, so equal styles are the same pointer
//! (`Style::ptr_eq`, which equality checks first) and a tree holds each style once.
use crate::Style;
use std::collections::HashSet;
use std::hash::{BuildHasherDefault, Hasher};

/// FxHash's multiply-rotate: a style hashes its own bits, which no outside party picks.
#[derive(Default)]
struct StyleHasher(u64);

impl StyleHasher {
    #[inline]
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for StyleHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.add(u64::from_le_bytes(word));
        }
    }

    #[inline]
    fn write_u8(&mut self, value: u8) {
        self.add(u64::from(value));
    }

    #[inline]
    fn write_u32(&mut self, value: u32) {
        self.add(u64::from(value));
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        self.add(value);
    }

    #[inline]
    fn write_usize(&mut self, value: usize) {
        self.add(value as u64);
    }

    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

/// Equal styles to one shared allocation: `intern` gives back the first style equal to the one
/// it gets. Optional: a style works the same uninterned; interning costs a hash and, on a hit, an
/// equality check (see the `intern` rows of `benches/style.rs`), and buys pointer-equal styles
/// and one copy of each in memory. The interner holds what it interned until `purge` or `clear`.
#[derive(Default)]
pub struct StyleInterner {
    styles: HashSet<Held, BuildHasherDefault<StyleHasher>>,
}

/// A held style as a set member. Equality is the style's: a style holding NaN is not equal to a
/// copy of itself, so its copies are held apart (a miss, never a wrong hit).
#[derive(PartialEq, Hash)]
struct Held(Style);

impl Eq for Held {}

impl StyleInterner {
    pub fn new() -> Self {
        Self::default()
    }

    /// The interned style equal to `style`: the one held already, else `style`, held from now on.
    /// Nested styles are compared whole, not interned on their own.
    pub fn intern(&mut self, style: Style) -> Style {
        if style.is_empty() {
            return Style::EMPTY;
        }
        let style = Held(style);
        if let Some(held) = self.styles.get(&style) {
            return held.0.clone();
        }
        let out = style.0.clone();
        self.styles.insert(style);
        out
    }

    /// Drops the styles nothing but the interner holds; how many it dropped.
    pub fn purge(&mut self) -> usize {
        let before = self.styles.len();
        self.styles.retain(|held| !held.0.is_unique());
        before - self.styles.len()
    }

    /// How many distinct styles it holds.
    pub fn len(&self) -> usize {
        self.styles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.styles.is_empty()
    }

    pub fn clear(&mut self) {
        self.styles.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HostKey, StyleKey};

    #[test]
    fn equal_styles_share_one_allocation() {
        let mut interner = StyleInterner::new();
        let make = || {
            Style::new()
                .with(StyleKey::Padding, 8)
                .with(StyleKey::Background, "#ff0000")
        };
        let first = interner.intern(make());
        let second = interner.intern(make());
        assert!(Style::ptr_eq(&first, &second));
        let other = interner.intern(make().with_host(HostKey::OverflowX, "auto"));
        assert!(!Style::ptr_eq(&first, &other));
        assert_eq!(interner.len(), 2);
        assert!(Style::ptr_eq(&interner.intern(Style::new()), &Style::EMPTY));
        drop((second, other));
        assert_eq!(interner.purge(), 1);
        drop(first);
        assert_eq!(interner.purge(), 1);
        assert!(interner.is_empty());
    }
}
