//! A node's `motionFrom`: what its transitions start from when it enters, by property (the
//! numbers of `NUMERIC_MOTION_PROPERTIES` and a transform). JSON and wire hosts' values are read
//! into it once as the node arrives; a Rust app fills it. What the protocol does not take is kept
//! as validation needs it, to reject it with the messages it always gave.
use super::NUMERIC_MOTION_PROPERTIES;
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize, Serializer};
use std::fmt;
use tarve_style::Transform;

/// A start value set to something other than a number: validation rejects it, and the transition
/// reads it as unset by the app (a transform field as its identity, not the target's).
const NOT_A_NUMBER: f64 = f64::NAN;

#[derive(Clone, Debug, Default)]
pub struct MotionFrom {
    /// Each of `NUMERIC_MOTION_PROPERTIES`' start, in that order.
    numbers: [Option<f64>; NUMERIC_MOTION_PROPERTIES.len()],
    pub transform: Option<MotionTransform>,
    /// The first property, in name order, that `motionFrom` does not take.
    unsupported: Option<Box<str>>,
    /// What was sent is not an object.
    not_object: bool,
}

/// `motionFrom.transform`.
#[derive(Clone, Debug)]
pub enum MotionTransform {
    /// Its fields (unset ones start at the target's).
    Fields(Transform),
    /// Anything but an object: validation rejects it.
    Other,
}

/// Two starts agree when both are the same number or neither is one.
fn same(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a == b || (a.is_nan() && b.is_nan()),
        (a, b) => a.is_none() && b.is_none(),
    }
}

impl PartialEq for MotionTransform {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Fields(a), Self::Fields(b)) => a
                .fields()
                .into_iter()
                .zip(b.fields())
                .all(|(a, b)| same(a, b)),
            (Self::Other, Self::Other) => true,
            _ => false,
        }
    }
}

impl PartialEq for MotionFrom {
    fn eq(&self, other: &Self) -> bool {
        self.numbers
            .iter()
            .zip(&other.numbers)
            .all(|(a, b)| same(*a, *b))
            && self.transform == other.transform
            && self.unsupported == other.unsupported
            && self.not_object == other.not_object
    }
}

impl MotionFrom {
    /// Sets the start of `property`, one of `NUMERIC_MOTION_PROPERTIES` (any other is left out).
    pub fn set(&mut self, property: &str, value: f64) {
        if let Some(index) = NUMERIC_MOTION_PROPERTIES
            .iter()
            .position(|name| *name == property)
        {
            self.numbers[index] = Some(value);
        }
    }

    /// The start of `property`, when it is set to a number.
    pub(crate) fn number(&self, property: &str) -> Option<f64> {
        let index = NUMERIC_MOTION_PROPERTIES
            .iter()
            .position(|name| *name == property)?;
        self.numbers[index].filter(|value| !value.is_nan())
    }

    /// The transform's start: its field `name` (a `Transform::NAMES` entry) when it is set, `None`
    /// inside when set to something other than a number.
    pub(crate) fn transform_field(transform: &Transform, name: &str) -> Option<Option<f64>> {
        let index = Transform::NAMES.iter().position(|field| *field == name)?;
        let value = transform.fields()[index]?;
        Some((!value.is_nan()).then_some(value))
    }

    /// What validation rejects of it on node `id`: the first property in name order, as a JSON
    /// object's members were checked.
    pub(crate) fn validate(&self, id: &str) -> Result<(), String> {
        if self.not_object {
            return Err(format!("motionFrom must be an object on {id}"));
        }
        let numbers = NUMERIC_MOTION_PROPERTIES
            .iter()
            .zip(&self.numbers)
            .filter(|(_, value)| value.is_some_and(|value| !value.is_finite()))
            .map(|(name, _)| (*name, 0));
        let transform =
            matches!(self.transform, Some(MotionTransform::Other)).then_some(("transform", 1));
        let unsupported = self.unsupported.as_deref().map(|name| (name, 2));
        match numbers
            .chain(transform)
            .chain(unsupported)
            .min_by_key(|(name, _)| *name)
        {
            None => Ok(()),
            Some((name, 0)) => Err(format!("motionFrom.{name} must be a finite number on {id}")),
            Some((_, 1)) => Err(format!(
                "motionFrom.transform must be a transform object on {id}"
            )),
            Some((name, _)) => Err(format!("Unsupported motionFrom property on {id}: {name}")),
        }
    }
}

impl<'de> Deserialize<'de> for MotionFrom {
    /// Any value: an object's members (the last of a name), or what validation rejects.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(FromVisitor)
    }
}

struct FromVisitor;

impl FromVisitor {
    fn not_object<E>(self) -> Result<MotionFrom, E> {
        Ok(MotionFrom {
            not_object: true,
            ..MotionFrom::default()
        })
    }
}

impl<'de> Visitor<'de> for FromVisitor {
    type Value = MotionFrom;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("motionFrom")
    }

    fn visit_bool<E>(self, _: bool) -> Result<MotionFrom, E> {
        self.not_object()
    }

    fn visit_i64<E>(self, _: i64) -> Result<MotionFrom, E> {
        self.not_object()
    }

    fn visit_u64<E>(self, _: u64) -> Result<MotionFrom, E> {
        self.not_object()
    }

    fn visit_f64<E>(self, _: f64) -> Result<MotionFrom, E> {
        self.not_object()
    }

    fn visit_str<E>(self, _: &str) -> Result<MotionFrom, E> {
        self.not_object()
    }

    fn visit_unit<E>(self) -> Result<MotionFrom, E> {
        Ok(MotionFrom::default())
    }

    fn visit_none<E>(self) -> Result<MotionFrom, E> {
        Ok(MotionFrom::default())
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<MotionFrom, D::Error> {
        deserializer.deserialize_any(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<MotionFrom, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        self.not_object()
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<MotionFrom, A::Error> {
        let mut out = MotionFrom::default();
        while let Some(name) = map.next_key_seed(NameSeed)? {
            match name {
                Name::Number(index) => out.numbers[index] = Some(map.next_value_seed(NumberSeed)?),
                Name::Transform => out.transform = Some(map.next_value_seed(TransformSeed)?),
                Name::Other(name) => {
                    map.next_value::<IgnoredAny>()?;
                    if out
                        .unsupported
                        .as_deref()
                        .is_none_or(|first| *name < *first)
                    {
                        out.unsupported = Some(name);
                    }
                }
            }
        }
        Ok(out)
    }
}

/// A member's name.
enum Name {
    Number(usize),
    Transform,
    Other(Box<str>),
}

struct NameSeed;

impl<'de> DeserializeSeed<'de> for NameSeed {
    type Value = Name;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Name, D::Error> {
        deserializer.deserialize_str(self)
    }
}

impl Visitor<'_> for NameSeed {
    type Value = Name;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a property name")
    }

    fn visit_str<E>(self, name: &str) -> Result<Name, E> {
        Ok(
            match NUMERIC_MOTION_PROPERTIES
                .iter()
                .position(|known| *known == name)
            {
                Some(index) => Name::Number(index),
                None if name == "transform" => Name::Transform,
                None => Name::Other(name.into()),
            },
        )
    }
}

/// A start value: a number, `NOT_A_NUMBER` for anything else.
struct NumberSeed;

impl<'de> DeserializeSeed<'de> for NumberSeed {
    type Value = f64;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<f64, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for NumberSeed {
    type Value = f64;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a number")
    }

    fn visit_i64<E>(self, value: i64) -> Result<f64, E> {
        Ok(value as f64)
    }

    fn visit_u64<E>(self, value: u64) -> Result<f64, E> {
        Ok(value as f64)
    }

    fn visit_f64<E>(self, value: f64) -> Result<f64, E> {
        Ok(value)
    }

    fn visit_bool<E>(self, _: bool) -> Result<f64, E> {
        Ok(NOT_A_NUMBER)
    }

    fn visit_str<E>(self, _: &str) -> Result<f64, E> {
        Ok(NOT_A_NUMBER)
    }

    fn visit_unit<E>(self) -> Result<f64, E> {
        Ok(NOT_A_NUMBER)
    }

    fn visit_none<E>(self) -> Result<f64, E> {
        Ok(NOT_A_NUMBER)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<f64, D::Error> {
        deserializer.deserialize_any(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<f64, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(NOT_A_NUMBER)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<f64, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(NOT_A_NUMBER)
    }
}

/// `transform`: an object's `Transform::NAMES` members (others left out, as the transition never
/// read them), `Other` for anything else.
struct TransformSeed;

impl<'de> DeserializeSeed<'de> for TransformSeed {
    type Value = MotionTransform;

    fn deserialize<D: Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<MotionTransform, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for TransformSeed {
    type Value = MotionTransform;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a transform object")
    }

    fn visit_bool<E>(self, _: bool) -> Result<MotionTransform, E> {
        Ok(MotionTransform::Other)
    }

    fn visit_i64<E>(self, _: i64) -> Result<MotionTransform, E> {
        Ok(MotionTransform::Other)
    }

    fn visit_u64<E>(self, _: u64) -> Result<MotionTransform, E> {
        Ok(MotionTransform::Other)
    }

    fn visit_f64<E>(self, _: f64) -> Result<MotionTransform, E> {
        Ok(MotionTransform::Other)
    }

    fn visit_str<E>(self, _: &str) -> Result<MotionTransform, E> {
        Ok(MotionTransform::Other)
    }

    fn visit_unit<E>(self) -> Result<MotionTransform, E> {
        Ok(MotionTransform::Other)
    }

    fn visit_none<E>(self) -> Result<MotionTransform, E> {
        Ok(MotionTransform::Other)
    }

    fn visit_some<D: Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<MotionTransform, D::Error> {
        deserializer.deserialize_any(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<MotionTransform, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(MotionTransform::Other)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<MotionTransform, A::Error> {
        let mut transform = Transform::default();
        while let Some(field) = map.next_key_seed(FieldSeed)? {
            match field.and_then(|name| transform.field_mut(name)) {
                Some(slot) => *slot = Some(map.next_value_seed(NumberSeed)?),
                None => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(MotionTransform::Fields(transform))
    }
}

/// A transform member's name: its `Transform::NAMES` entry, if any.
struct FieldSeed;

impl<'de> DeserializeSeed<'de> for FieldSeed {
    type Value = Option<&'static str>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_str(self)
    }
}

impl Visitor<'_> for FieldSeed {
    type Value = Option<&'static str>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a transform field")
    }

    fn visit_str<E>(self, name: &str) -> Result<Self::Value, E> {
        Ok(Transform::NAMES
            .iter()
            .find(|field| **field == name)
            .copied())
    }
}

/// A start as JSON writes it: a whole number as an integer, `null` for one that is not finite.
struct Written(f64);

impl Serialize for Written {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value = self.0;
        if !value.is_finite() {
            serializer.serialize_unit()
        } else if value.fract() == 0.0 && value.abs() < 9.0e15 {
            serializer.serialize_i64(value as i64)
        } else {
            serializer.serialize_f64(value)
        }
    }
}

struct WrittenTransform<'a>(&'a Transform);

impl Serialize for WrittenTransform<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        for (name, value) in Transform::NAMES.iter().zip(self.0.fields()) {
            if let Some(value) = value {
                map.serialize_entry(name, &Written(value))?;
            }
        }
        map.end()
    }
}

impl Serialize for MotionFrom {
    /// As an object of the starts set, in name order; `null` when it was not one.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.not_object {
            return serializer.serialize_unit();
        }
        let mut members: Vec<(&str, Option<Member<'_>>)> = NUMERIC_MOTION_PROPERTIES
            .iter()
            .zip(&self.numbers)
            .filter_map(|(name, value)| Some((*name, Some(Member::Number(Written((*value)?))))))
            .collect();
        if let Some(transform) = &self.transform {
            members.push((
                "transform",
                match transform {
                    MotionTransform::Fields(fields) => {
                        Some(Member::Transform(WrittenTransform(fields)))
                    }
                    MotionTransform::Other => None,
                },
            ));
        }
        if let Some(name) = &self.unsupported {
            members.push((&**name, None));
        }
        members.sort_unstable_by_key(|(name, _)| *name);
        let mut map = serializer.serialize_map(Some(members.len()))?;
        for (name, member) in members {
            map.serialize_entry(name, &member)?;
        }
        map.end()
    }
}

enum Member<'a> {
    Number(Written),
    Transform(WrittenTransform<'a>),
}

impl Serialize for Member<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Number(number) => number.serialize(serializer),
            Self::Transform(transform) => transform.serialize(serializer),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(json: &str) -> MotionFrom {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn validation_rejects_the_first_member_in_name_order_with_the_messages_it_gave() {
        let cases = [
            (r#"5"#, Err("motionFrom must be an object on n")),
            (r#"[1]"#, Err("motionFrom must be an object on n")),
            (r#"{}"#, Ok(())),
            (
                r#"{"opacity": 0, "transform": {"y": 20, "skew": "x"}}"#,
                Ok(()),
            ),
            (
                r#"{"opacity": "0"}"#,
                Err("motionFrom.opacity must be a finite number on n"),
            ),
            (r#"{"opacity": "0", "opacity": 1}"#, Ok(())),
            (
                r#"{"zeta": 1, "opacity": null}"#,
                Err("motionFrom.opacity must be a finite number on n"),
            ),
            (
                r#"{"alpha": 1, "opacity": null}"#,
                Err("Unsupported motionFrom property on n: alpha"),
            ),
            (
                r#"{"background": 1, "zz": 2}"#,
                Err("Unsupported motionFrom property on n: background"),
            ),
            (
                r#"{"width": true, "transform": "translateY(4px)"}"#,
                Err("motionFrom.transform must be a transform object on n"),
            ),
            (
                r#"{"top": [], "transform": 3}"#,
                Err("motionFrom.top must be a finite number on n"),
            ),
            (
                r#"{"transform": null}"#,
                Err("motionFrom.transform must be a transform object on n"),
            ),
        ];
        for (json, expected) in cases {
            let expected = expected.map_err(str::to_string);
            assert_eq!(read(json).validate("n"), expected, "{json}");
        }
    }

    #[test]
    fn starts_read_as_the_transition_takes_them() {
        let from = read(
            r#"{"opacity": 0.5, "radius": "x", "transform": {"y": 20, "scale": "big", "skew": 1}}"#,
        );
        assert_eq!(from.number("opacity"), Some(0.5));
        assert_eq!(from.number("radius"), None, "not a number");
        assert_eq!(from.number("width"), None, "unset");
        let Some(MotionTransform::Fields(transform)) = &from.transform else {
            panic!("{from:?}");
        };
        assert_eq!(
            MotionFrom::transform_field(transform, "y"),
            Some(Some(20.0))
        );
        assert_eq!(
            MotionFrom::transform_field(transform, "scale"),
            Some(None),
            "set, not a number"
        );
        assert_eq!(
            MotionFrom::transform_field(transform, "x"),
            None,
            "unset: the target's"
        );
        assert_eq!(
            serde_json::to_value(&from).unwrap(),
            json!({ "opacity": 0.5, "radius": null, "transform": { "y": 20, "scale": null } })
        );
        let mut made = MotionFrom::default();
        made.set("opacity", 0.5);
        made.set("radius", f64::NAN);
        made.transform = Some(MotionTransform::Fields(Transform {
            y: Some(20.0),
            scale: Some(f64::NAN),
            ..Transform::default()
        }));
        assert_eq!(made, from, "a Rust app's equals the JSON one");
    }
}
