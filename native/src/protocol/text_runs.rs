//! A text node's styled runs (`<strong>`, `<a>`, … inside a paragraph), their styles typed as a
//! node's is: JSON and wire hosts' runs are read straight into them, a Rust app builds them.
use super::NodeStyle;
use super::style_table::{run_style, serialize_style};
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::ser::SerializeMap;
use std::fmt;

/// A styled range of a text node's `text`: UTF-8 byte offsets, its style and the link id it reports.
#[derive(Clone, Debug, PartialEq, Hash)]
pub struct TextRun {
    pub start: usize,
    pub end: usize,
    pub style: NodeStyle,
    pub id: Option<String>,
}

/// A text node's runs, in order. Read from JSON as native always read them: an entry without
/// whole, non-negative `start` and `end` is left out, any value but an array holds none.
#[derive(Clone, Debug, Default, PartialEq, Hash)]
pub struct TextRuns(pub Vec<TextRun>);

impl std::ops::Deref for TextRuns {
    type Target = Vec<TextRun>;

    fn deref(&self) -> &Vec<TextRun> {
        &self.0
    }
}

impl std::ops::DerefMut for TextRuns {
    fn deref_mut(&mut self) -> &mut Vec<TextRun> {
        &mut self.0
    }
}

/// Runs from their JSON, as a host's are read.
#[cfg(test)]
pub(crate) fn runs_from_json(value: serde_json::Value) -> Option<TextRuns> {
    serde_json::from_value(value).unwrap()
}

impl serde::Serialize for TextRun {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Style<'a>(&'a NodeStyle);
        impl serde::Serialize for Style<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serialize_style(&self.0, serializer)
            }
        }
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("start", &self.start)?;
        map.serialize_entry("end", &self.end)?;
        map.serialize_entry("style", &Style(&self.style))?;
        if let Some(id) = &self.id {
            map.serialize_entry("id", id)?;
        }
        map.end()
    }
}

impl serde::Serialize for TextRuns {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for TextRuns {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(RunsVisitor)
    }
}

/// Consumes any value: what a run reads as nothing.
macro_rules! nothing {
    ($value:ty, $none:expr) => {
        fn visit_bool<E>(self, _: bool) -> Result<$value, E> {
            Ok($none)
        }
        fn visit_i64<E>(self, _: i64) -> Result<$value, E> {
            Ok($none)
        }
        fn visit_f64<E>(self, _: f64) -> Result<$value, E> {
            Ok($none)
        }
        fn visit_str<E>(self, _: &str) -> Result<$value, E> {
            Ok($none)
        }
        fn visit_unit<E>(self) -> Result<$value, E> {
            Ok($none)
        }
        fn visit_none<E>(self) -> Result<$value, E> {
            Ok($none)
        }
    };
}

struct RunsVisitor;

impl<'de> Visitor<'de> for RunsVisitor {
    type Value = TextRuns;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("text runs")
    }

    nothing!(TextRuns, TextRuns::default());

    fn visit_u64<E>(self, _: u64) -> Result<TextRuns, E> {
        Ok(TextRuns::default())
    }

    fn visit_some<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<TextRuns, D::Error> {
        deserializer.deserialize_any(self)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<TextRuns, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(TextRuns::default())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<TextRuns, A::Error> {
        let mut runs = Vec::with_capacity(seq.size_hint().unwrap_or(0));
        while let Some(run) = seq.next_element_seed(RunSeed)? {
            runs.extend(run);
        }
        Ok(TextRuns(runs))
    }
}

/// An entry of the runs: a run, or `None` for anything else.
struct RunSeed;

impl<'de> DeserializeSeed<'de> for RunSeed {
    type Value = Option<TextRun>;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for RunSeed {
    type Value = Option<TextRun>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a text run")
    }

    nothing!(Option<TextRun>, None);

    fn visit_u64<E>(self, _: u64) -> Result<Option<TextRun>, E> {
        Ok(None)
    }

    fn visit_some<D: serde::Deserializer<'de>>(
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
        let (mut start, mut end, mut style, mut id) = (None, None, NodeStyle::EMPTY, None);
        while let Some(field) = map.next_key_seed(Field)? {
            // A name written twice keeps its last value, as a JSON object does.
            match field {
                Some(RunField::Start) => start = map.next_value_seed(Offset)?,
                Some(RunField::End) => end = map.next_value_seed(Offset)?,
                Some(RunField::Style) => style = map.next_value_seed(RunStyle)?,
                Some(RunField::Id) => id = map.next_value_seed(Id)?,
                None => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(start.zip(end).map(|(start, end)| TextRun {
            start,
            end,
            style,
            id,
        }))
    }
}

enum RunField {
    Start,
    End,
    Style,
    Id,
}

/// A run's field name, without allocating; `None` for one a run does not have.
struct Field;

impl<'de> DeserializeSeed<'de> for Field {
    type Value = Option<RunField>;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_str(self)
    }
}

impl Visitor<'_> for Field {
    type Value = Option<RunField>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a run field")
    }

    fn visit_str<E>(self, name: &str) -> Result<Self::Value, E> {
        Ok(match name {
            "start" => Some(RunField::Start),
            "end" => Some(RunField::End),
            "style" => Some(RunField::Style),
            "id" => Some(RunField::Id),
            _ => None,
        })
    }
}

/// A run's `start` or `end`: a whole, non-negative number (JSON's `as_u64`), else `None`.
struct Offset;

impl<'de> DeserializeSeed<'de> for Offset {
    type Value = Option<usize>;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Offset {
    type Value = Option<usize>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a text offset")
    }

    nothing!(Option<usize>, None);

    fn visit_u64<E>(self, value: u64) -> Result<Option<usize>, E> {
        Ok(usize::try_from(value).ok())
    }

    fn visit_some<D: serde::Deserializer<'de>>(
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

/// A run's `id`: a string, else `None`.
struct Id;

impl<'de> DeserializeSeed<'de> for Id {
    type Value = Option<String>;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Id {
    type Value = Option<String>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a run id")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Option<String>, E> {
        Ok(None)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Option<String>, E> {
        Ok(None)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Option<String>, E> {
        Ok(None)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Option<String>, E> {
        Ok(None)
    }
    fn visit_str<E>(self, id: &str) -> Result<Option<String>, E> {
        Ok(Some(id.to_owned()))
    }
    fn visit_string<E>(self, id: String) -> Result<Option<String>, E> {
        Ok(Some(id))
    }
    fn visit_unit<E>(self) -> Result<Option<String>, E> {
        Ok(None)
    }
    fn visit_none<E>(self) -> Result<Option<String>, E> {
        Ok(None)
    }

    fn visit_some<D: serde::Deserializer<'de>>(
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

/// A run's `style`: an object read as a node's style is; anything else (an index into the style
/// table too, which runs never name) is no style.
struct RunStyle;

impl<'de> DeserializeSeed<'de> for RunStyle {
    type Value = NodeStyle;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<NodeStyle, D::Error> {
        run_style(deserializer)
    }
}
