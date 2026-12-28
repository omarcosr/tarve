//! A code, diff or markdown node's `syntaxTheme`: its colour for each highlight kind. JSON and wire
//! hosts' values are read into it once as the node arrives; a Rust app makes one per theme and
//! shares it. Without the `syntax-theme` feature (which `syntax` brings) nothing is highlighted:
//! any value reads as none.
#[cfg(not(feature = "syntax-theme"))]
use serde::de::{Deserializer, IgnoredAny};
#[cfg(not(feature = "syntax-theme"))]
use serde::{Deserialize, Serialize, Serializer};
use tarve_syntax::HighlightKind;

#[cfg(feature = "syntax-theme")]
pub use colours::SyntaxTheme;

#[cfg(feature = "syntax-theme")]
mod colours {
    use super::HighlightKind;
    use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
    use serde::ser::SerializeMap;
    use serde::{Deserialize, Serialize, Serializer};
    use std::fmt;
    use std::sync::Arc;

    type Colours = [Option<Box<str>>; HighlightKind::ALL.len()];

    /// Colours by `HighlightKind` (named by its `key`), each a CSS colour as sent; a kind without
    /// one paints in its default. A clone shares them.
    #[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
    pub struct SyntaxTheme(Option<Arc<Colours>>);

    impl SyntaxTheme {
        /// No theme: every kind in its default colour.
        pub const NONE: Self = Self(None);

        /// The theme of `colours`, each by its kind's name (`HighlightKind::key`); a name of no
        /// kind is left out.
        pub fn new<'a>(colours: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
            let mut out = Colours::default();
            for (name, colour) in colours {
                if let Some(kind) = HighlightKind::from_key(name) {
                    out[kind as usize] = Some(colour.into());
                }
            }
            Self(Some(Arc::new(out)))
        }

        /// `kind`'s colour, when the theme sets one.
        pub(crate) fn color(&self, kind: HighlightKind) -> Option<&str> {
            self.0.as_ref()?[kind as usize].as_deref()
        }

        pub(crate) fn is_set(&self) -> bool {
            self.0.is_some()
        }

        /// Whether both hold the same colours, not only equal ones (one theme's, shared).
        pub fn shares(&self, other: &Self) -> bool {
            match (&self.0, &other.0) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (a, b) => a.is_none() && b.is_none(),
            }
        }
    }

    impl<'de> Deserialize<'de> for SyntaxTheme {
        /// Any value: an object's string members of a kind's name (the last of a name), nothing
        /// from anything else, as `Value` indexing read them.
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            deserializer.deserialize_any(ThemeVisitor)
        }
    }

    struct ThemeVisitor;

    impl<'de> Visitor<'de> for ThemeVisitor {
        type Value = SyntaxTheme;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a syntax theme")
        }

        fn visit_bool<E>(self, _: bool) -> Result<SyntaxTheme, E> {
            Ok(SyntaxTheme::NONE)
        }

        fn visit_i64<E>(self, _: i64) -> Result<SyntaxTheme, E> {
            Ok(SyntaxTheme::NONE)
        }

        fn visit_u64<E>(self, _: u64) -> Result<SyntaxTheme, E> {
            Ok(SyntaxTheme::NONE)
        }

        fn visit_f64<E>(self, _: f64) -> Result<SyntaxTheme, E> {
            Ok(SyntaxTheme::NONE)
        }

        fn visit_str<E>(self, _: &str) -> Result<SyntaxTheme, E> {
            Ok(SyntaxTheme::NONE)
        }

        fn visit_unit<E>(self) -> Result<SyntaxTheme, E> {
            Ok(SyntaxTheme::NONE)
        }

        fn visit_none<E>(self) -> Result<SyntaxTheme, E> {
            Ok(SyntaxTheme::NONE)
        }

        fn visit_some<D: Deserializer<'de>>(
            self,
            deserializer: D,
        ) -> Result<SyntaxTheme, D::Error> {
            deserializer.deserialize_any(self)
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<SyntaxTheme, A::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(SyntaxTheme::NONE)
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<SyntaxTheme, A::Error> {
            let mut out = Colours::default();
            while let Some(kind) = map.next_key_seed(KindSeed)? {
                match kind {
                    Some(kind) => out[kind as usize] = map.next_value_seed(ColourSeed)?,
                    None => {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
            }
            Ok(SyntaxTheme(Some(Arc::new(out))))
        }
    }

    /// A member's name: the kind it names, if any.
    struct KindSeed;

    impl<'de> DeserializeSeed<'de> for KindSeed {
        type Value = Option<HighlightKind>;

        fn deserialize<D: Deserializer<'de>>(
            self,
            deserializer: D,
        ) -> Result<Self::Value, D::Error> {
            deserializer.deserialize_str(self)
        }
    }

    impl Visitor<'_> for KindSeed {
        type Value = Option<HighlightKind>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a highlight kind's name")
        }

        fn visit_str<E>(self, name: &str) -> Result<Self::Value, E> {
            Ok(HighlightKind::from_key(name))
        }
    }

    /// A member's value: a string, or none for any other value.
    struct ColourSeed;

    impl<'de> DeserializeSeed<'de> for ColourSeed {
        type Value = Option<Box<str>>;

        fn deserialize<D: Deserializer<'de>>(
            self,
            deserializer: D,
        ) -> Result<Self::Value, D::Error> {
            deserializer.deserialize_any(self)
        }
    }

    impl<'de> Visitor<'de> for ColourSeed {
        type Value = Option<Box<str>>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a colour")
        }

        fn visit_str<E>(self, colour: &str) -> Result<Self::Value, E> {
            Ok(Some(colour.into()))
        }

        fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D: Deserializer<'de>>(
            self,
            deserializer: D,
        ) -> Result<Self::Value, D::Error> {
            deserializer.deserialize_any(self)
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(None)
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
            Ok(None)
        }
    }

    impl Serialize for SyntaxTheme {
        /// The colours set, by kind name; `null` for no theme.
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let Some(colours) = &self.0 else {
                return serializer.serialize_unit();
            };
            let mut map = serializer.serialize_map(None)?;
            for (kind, colour) in HighlightKind::ALL.iter().zip(colours.iter()) {
                if let Some(colour) = colour {
                    map.serialize_entry(kind.key(), colour)?;
                }
            }
            map.end()
        }
    }
}

/// Without the `syntax-theme` feature: nothing is highlighted, so whatever was sent is read as no
/// theme.
#[cfg(not(feature = "syntax-theme"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SyntaxTheme;

#[cfg(not(feature = "syntax-theme"))]
impl SyntaxTheme {
    pub const NONE: Self = Self;

    pub(crate) fn color(&self, _: HighlightKind) -> Option<&str> {
        None
    }

    pub(crate) fn is_set(&self) -> bool {
        false
    }
}

#[cfg(not(feature = "syntax-theme"))]
impl<'de> Deserialize<'de> for SyntaxTheme {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_ignored_any(IgnoredAny)?;
        Ok(Self)
    }
}

#[cfg(not(feature = "syntax-theme"))]
impl Serialize for SyntaxTheme {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_unit()
    }
}

#[cfg(all(test, feature = "syntax-theme"))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn kinds_index_their_colours_by_declaration_order() {
        for (index, kind) in HighlightKind::ALL.iter().enumerate() {
            assert_eq!(*kind as usize, index);
            assert_eq!(HighlightKind::from_key(kind.key()), Some(*kind));
        }
    }

    #[test]
    fn a_theme_reads_the_string_members_of_kinds_as_value_indexing_did() {
        let theme: SyntaxTheme = serde_json::from_str(
            r##"{"keyword": "#ff0000", "comment": 7, "unknown": "#00ff00", "string": "#111111", "string": "#222222"}"##,
        )
        .unwrap();
        assert_eq!(theme.color(HighlightKind::Keyword), Some("#ff0000"));
        assert_eq!(theme.color(HighlightKind::Comment), None, "not a string");
        assert_eq!(
            theme.color(HighlightKind::String),
            Some("#222222"),
            "the last of a name"
        );
        assert_eq!(
            serde_json::to_value(&theme).unwrap(),
            json!({ "keyword": "#ff0000", "string": "#222222" })
        );
        for other in [json!(null), json!("x"), json!(3), json!([1, "a"])] {
            let theme: SyntaxTheme = serde_json::from_value(other.clone()).unwrap();
            assert!(!theme.is_set(), "{other}");
        }
        assert_eq!(
            SyntaxTheme::new([
                ("keyword", "#ff0000"),
                ("string", "#222222"),
                ("nothing", "#000")
            ]),
            serde_json::from_value(json!({ "keyword": "#ff0000", "string": "#222222" })).unwrap(),
        );
    }
}
