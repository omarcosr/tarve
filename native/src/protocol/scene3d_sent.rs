//! A node's `scene3d` in a library built without the `scene3d` feature: nothing reads its fields,
//! but a scene reports again that it cannot show once the app changes it (`scene3d_off.rs`), so
//! the node keeps a fingerprint of what was sent: equal values (as JSON compares them) have equal
//! ones.
use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize, Serializer};
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};

/// The fingerprint; `NONE` for no value (absent or `null`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Scene3dSent(u64);

impl Scene3dSent {
    pub const NONE: Self = Self(0);

    /// Of a value hashed into `hasher` (a Rust app's fields), never `NONE`.
    pub fn of(hasher: &impl Hasher) -> Self {
        Self(hasher.finish().max(1))
    }

    pub(crate) fn is_none(&self) -> bool {
        *self == Self::NONE
    }
}

impl<'de> Deserialize<'de> for Scene3dSent {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match deserializer.deserialize_any(Fingerprint)? {
            None => Ok(Self::NONE),
            Some(hash) => Ok(Self(hash.max(1))),
        }
    }
}

impl Serialize for Scene3dSent {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_unit()
    }
}

/// A value's hash: numbers, strings, lists in order, an object's members in name order (the last
/// of a name); `None` for `null`.
struct Fingerprint;

fn hash(value: impl Hash) -> Option<u64> {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    Some(hasher.finish())
}

impl<'de> DeserializeSeed<'de> for Fingerprint {
    type Value = Option<u64>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Option<u64>, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Fingerprint {
    type Value = Option<u64>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Option<u64>, E> {
        Ok(hash((1u8, value)))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Option<u64>, E> {
        Ok(match u64::try_from(value) {
            Ok(value) => hash((3u8, value)),
            Err(_) => hash((2u8, value)),
        })
    }

    fn visit_u64<E>(self, value: u64) -> Result<Option<u64>, E> {
        Ok(hash((3u8, value)))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Option<u64>, E> {
        if !value.is_finite() {
            return Ok(None);
        }
        Ok(hash((4u8, if value == 0.0 { 0 } else { value.to_bits() })))
    }

    fn visit_str<E>(self, value: &str) -> Result<Option<u64>, E> {
        Ok(hash((5u8, value)))
    }

    fn visit_unit<E>(self) -> Result<Option<u64>, E> {
        Ok(None)
    }

    fn visit_none<E>(self) -> Result<Option<u64>, E> {
        Ok(None)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Option<u64>, D::Error> {
        deserializer.deserialize_any(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Option<u64>, A::Error> {
        let mut hasher = DefaultHasher::new();
        6u8.hash(&mut hasher);
        while let Some(item) = seq.next_element_seed(Fingerprint)? {
            item.hash(&mut hasher);
        }
        Ok(Some(hasher.finish()))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Option<u64>, A::Error> {
        let mut members: Vec<(String, Option<u64>)> = Vec::new();
        while let Some(name) = map.next_key::<String>()? {
            let value = map.next_value_seed(Fingerprint)?;
            match members.iter_mut().find(|(known, _)| *known == name) {
                Some(member) => member.1 = value,
                None => members.push((name, value)),
            }
        }
        members.sort_unstable();
        Ok(hash((7u8, members)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(json: &str) -> Scene3dSent {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn equal_values_as_json_compares_them_have_equal_fingerprints() {
        assert_eq!(of("null"), Scene3dSent::NONE);
        assert_ne!(of("{}"), Scene3dSent::NONE);
        assert_eq!(
            of(r#"{"a": 1, "b": [1, 2.5]}"#),
            of(r#"{"b": [1, 2.5], "a": 1}"#)
        );
        assert_eq!(of(r#"{"a": 2, "a": 1}"#), of(r#"{"a": 1}"#));
        assert_ne!(of(r#"{"a": 1}"#), of(r#"{"a": 1.5}"#));
        assert_ne!(of(r#"{"spin": [0, 1, 0]}"#), of(r#"{"spin": [0, 0, 1]}"#));
        assert_ne!(of(r#"{"a": "1"}"#), of(r#"{"a": 1}"#));
    }
}
