//! Node styles as the protocol carries them: read into typed styles (`tarve_style::Style`, no JSON
//! kept), interned (equal styles are one allocation), and the first document's style table (each
//! style written once, nodes naming theirs by index).
use super::*;
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use std::fmt;
use tarve_style::{StyleData, StyleValue};

static OBJECT: StyleData = StyleData::new(&[], &[]);

/// An empty style object (`{}`), told apart from no style (`NodeStyle::EMPTY`, which a node writes
/// as `null`): a node writes its style back as it was read.
pub(crate) const EMPTY_OBJECT: NodeStyle = NodeStyle::from_static(&OBJECT);

/// `key`'s value from its JSON: a nested style (`hover`, …) read as a node's style is (keys outside
/// the schema left out, `null`s held), anything else as tarve-style reads it.
pub(crate) fn value_from_json(key: StyleKey, value: &Value) -> StyleValue {
    match value {
        Value::Null => StyleValue::Null,
        Value::Object(map) if key.is_nested() => StyleValue::Style(NodeStyle::from_typed(
            map.iter()
                .filter_map(|(name, value)| {
                    let key = StyleKey::from_name(name)?;
                    Some((key, value_from_json(key, value)))
                })
                .collect(),
        )),
        // Only a nested style's object can fail tarve-style's read (a key outside the schema).
        _ => StyleValue::from_json(key, value).unwrap_or(StyleValue::Null),
    }
}

/// A node's style from its JSON value, interned: an object (keys outside the schema left out, as
/// native never reads them; a `null` held, read as unset); anything else is no style.
pub(crate) fn style_from_json(value: &Value) -> NodeStyle {
    match value {
        Value::Object(map) => from_entries(
            map.iter()
                .filter_map(|(name, value)| {
                    let key = StyleKey::from_name(name)?;
                    Some((key, value_from_json(key, value)))
                })
                .collect(),
        ),
        _ => NodeStyle::EMPTY,
    }
}

/// A style object's entries as a node's style: interned, `EMPTY_OBJECT` for none.
pub(crate) fn from_entries(entries: Vec<(StyleKey, StyleValue)>) -> NodeStyle {
    if entries.is_empty() {
        EMPTY_OBJECT
    } else {
        intern(NodeStyle::from_typed(entries))
    }
}

/// `style` with a node set's keys written over it, interned.
pub(crate) fn merge_set(style: &NodeStyle, set: StyleSet) -> NodeStyle {
    let mut entries: Vec<_> = style
        .iter()
        .map(|(key, value)| (key, value.clone()))
        .collect();
    entries.extend(set);
    from_entries(entries).current_of(style)
}

/// A node's `style` as JSON writes it: `null` for none.
pub(super) fn serialize_style<S: serde::Serializer>(
    style: &&NodeStyle,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if NodeStyle::ptr_eq(style, &NodeStyle::EMPTY) {
        serializer.serialize_unit()
    } else {
        style.to_json().serialize(serializer)
    }
}

/// A node's `style` from JSON: a style object, `null`, or an index into the document's style table.
pub(super) fn node_style<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<NodeStyle, D::Error> {
    deserializer.deserialize_any(StyleVisitor { table: false })
}

/// A text run's `style` from JSON: an object read as a node's style is; anything else (an index
/// too, which runs never name) is no style.
pub(super) fn run_style<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<NodeStyle, D::Error> {
    deserializer.deserialize_any(StyleVisitor { table: true })
}

/// A style object's key: its `StyleKey`, `None` for a name outside the schema.
struct KeySeed;

impl<'de> DeserializeSeed<'de> for KeySeed {
    type Value = Option<StyleKey>;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_str(self)
    }
}

impl Visitor<'_> for KeySeed {
    type Value = Option<StyleKey>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a style key")
    }

    fn visit_str<E: serde::de::Error>(self, name: &str) -> Result<Self::Value, E> {
        Ok(StyleKey::from_name(name))
    }
}

/// `key`'s value read straight from JSON: what `value_from_json` makes of its `Value`, without one
/// for a number, a boolean, a string or a nested style.
struct ValueSeed(StyleKey);

impl<'de> DeserializeSeed<'de> for ValueSeed {
    type Value = StyleValue;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<StyleValue, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for ValueSeed {
    type Value = StyleValue;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a style value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<StyleValue, E> {
        Ok(StyleValue::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<StyleValue, E> {
        Ok(StyleValue::Number(value as f64))
    }

    fn visit_u64<E>(self, value: u64) -> Result<StyleValue, E> {
        Ok(StyleValue::Number(value as f64))
    }

    fn visit_f64<E>(self, value: f64) -> Result<StyleValue, E> {
        Ok(StyleValue::Number(value))
    }

    fn visit_str<E>(self, text: &str) -> Result<StyleValue, E> {
        Ok(StyleValue::from_json_text(self.0, text))
    }

    fn visit_unit<E>(self) -> Result<StyleValue, E> {
        Ok(StyleValue::Null)
    }

    fn visit_none<E>(self) -> Result<StyleValue, E> {
        Ok(StyleValue::Null)
    }

    fn visit_some<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<StyleValue, D::Error> {
        deserializer.deserialize_any(self)
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<StyleValue, A::Error> {
        if self.0.is_nested() {
            return Ok(StyleValue::Style(NodeStyle::from_typed(entries(map)?)));
        }
        let value = Value::deserialize(serde::de::value::MapAccessDeserializer::new(map))?;
        Ok(value_from_json(self.0, &value))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<StyleValue, A::Error> {
        let value = Value::deserialize(serde::de::value::SeqAccessDeserializer::new(seq))?;
        Ok(value_from_json(self.0, &value))
    }
}

/// A style object's entries, keys outside the schema left out.
fn entries<'de, A: MapAccess<'de>>(mut map: A) -> Result<Vec<(StyleKey, StyleValue)>, A::Error> {
    let mut entries = Vec::with_capacity(map.size_hint().unwrap_or(8));
    while let Some(key) = map.next_key_seed(KeySeed)? {
        match key {
            Some(key) => entries.push((key, map.next_value_seed(ValueSeed(key))?)),
            None => {
                map.next_value::<IgnoredAny>()?;
            }
        }
    }
    Ok(entries)
}

/// A node's style: an object, `null`, or (not in the style table itself, `table`) an index into
/// the table. Any other value is no style, as native read nothing from it.
struct StyleVisitor {
    table: bool,
}

impl<'de> Visitor<'de> for StyleVisitor {
    type Value = NodeStyle;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a style")
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<NodeStyle, A::Error> {
        Ok(from_entries(entries(map)?))
    }

    fn visit_u64<E: serde::de::Error>(self, index: u64) -> Result<NodeStyle, E> {
        if self.table {
            return Ok(NodeStyle::EMPTY);
        }
        STYLE_TABLE.with(|table| {
            table.borrow().get(index as usize).cloned().ok_or_else(|| {
                E::custom(format!(
                    "style {index} is not in the document's style table"
                ))
            })
        })
    }

    fn visit_i64<E>(self, _: i64) -> Result<NodeStyle, E> {
        Ok(NodeStyle::EMPTY)
    }

    fn visit_f64<E>(self, _: f64) -> Result<NodeStyle, E> {
        Ok(NodeStyle::EMPTY)
    }

    fn visit_bool<E>(self, _: bool) -> Result<NodeStyle, E> {
        Ok(NodeStyle::EMPTY)
    }

    fn visit_str<E>(self, _: &str) -> Result<NodeStyle, E> {
        Ok(NodeStyle::EMPTY)
    }

    fn visit_unit<E>(self) -> Result<NodeStyle, E> {
        Ok(NodeStyle::EMPTY)
    }

    fn visit_none<E>(self) -> Result<NodeStyle, E> {
        Ok(NodeStyle::EMPTY)
    }

    fn visit_some<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<NodeStyle, D::Error> {
        deserializer.deserialize_any(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<NodeStyle, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(NodeStyle::EMPTY)
    }
}

/// A style of the document's style table.
struct TableStyle(NodeStyle);

impl<'de> Deserialize<'de> for TableStyle {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_any(StyleVisitor { table: true })
            .map(TableStyle)
    }
}

/// A node set's style keys straight from JSON (keys outside the schema left out; `null` clears).
impl<'de> Deserialize<'de> for StyleSet {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct SetVisitor;

        impl<'de> Visitor<'de> for SetVisitor {
            type Value = StyleSet;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<StyleSet, A::Error> {
                Ok(entries(map)?.into_iter().collect())
            }
        }

        deserializer.deserialize_map(SetVisitor)
    }
}

/// The document's root, then the style table let go: it serves only this document's nodes.
pub(super) fn root_then_clear<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Node, D::Error> {
    let root = Node::deserialize(deserializer);
    clear_style_table();
    root
}

thread_local! {
    /// The style table of the document being parsed (`Document::styles`), for its nodes'
    /// numeric styles. JSON writes it before the root, so it is filled before any node.
    static STYLE_TABLE: std::cell::RefCell<Vec<NodeStyle>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Fills the style table from a document's `styles` (see `STYLE_TABLE`).
pub(super) fn install_style_table<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<(), D::Error> {
    let styles = Vec::<TableStyle>::deserialize(deserializer)?;
    STYLE_TABLE
        .with(|table| *table.borrow_mut() = styles.into_iter().map(|style| style.0).collect());
    Ok(())
}

/// Lets go of the last document's style table once it is parsed.
pub(crate) fn clear_style_table() {
    STYLE_TABLE.with(|table| *table.borrow_mut() = Vec::new());
}

/// The live styles, and the count at which those no node holds any more (the interner's handle
/// the only one) are let go.
struct Interned {
    styles: tarve_style::StyleInterner,
    purge_at: usize,
}

/// The shared style equal to `style`: equal styles are one allocation, compared by address first.
pub(crate) fn intern(style: NodeStyle) -> NodeStyle {
    if style.is_empty() {
        return style;
    }
    static STYLES: std::sync::Mutex<Option<Interned>> = std::sync::Mutex::new(None);
    let Ok(mut guard) = STYLES.lock() else {
        return style;
    };
    let interned = guard.get_or_insert_with(|| Interned {
        styles: tarve_style::StyleInterner::new(),
        purge_at: 1024,
    });
    let style = interned.styles.intern(style);
    if interned.styles.len() >= interned.purge_at {
        interned.styles.purge();
        interned.purge_at = (interned.styles.len() * 2).max(1024);
    }
    style
}
