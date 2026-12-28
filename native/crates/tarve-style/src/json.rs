//! The native protocol's JSON form of a style (feature `json`), lossless both ways for every
//! schema key: `Style::from_json(v).to_json()` gives back `v`, and a style written and read again
//! is equal to itself. Host keys read and write as TSX style objects have them (`"inline": true`,
//! `"overflowX": "auto"`); native never gets them (`Style::without_host`).
use crate::{
    AnyKey, Gradient, GradientKind, HostKey, Shadow, Style, StyleKey, StyleValue, StyleValueKind,
    Transform,
    convert::{Coerce, typed_string, written},
    typed::{self, Shape, Tree},
};
use serde_json::{Map, Number, Value};
use std::fmt;

/// A style JSON object native would not hold: what and where (`hover.opacity`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonError {
    pub path: String,
    pub message: String,
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

impl std::error::Error for JsonError {}

impl Style {
    /// A style from its JSON object. A key outside the schema and the host keys is an error; a
    /// `null` value is left out (native reads it as unset).
    pub fn from_json(value: &Value) -> Result<Style, JsonError> {
        style_from_json(value, "")
    }

    /// A style from JSON text: `from_json` without a `Value` of the whole object.
    pub fn from_json_str(text: &str) -> Result<Style, JsonError> {
        serde_json::from_str(text).map_err(|error| JsonError {
            path: String::new(),
            message: error.to_string(),
        })
    }

    /// The style's JSON object, host keys too.
    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        for (key, value) in self.iter() {
            map.insert(key.name().to_owned(), value.to_json(key));
        }
        for (key, value) in self.host_iter() {
            map.insert(key.name().to_owned(), encode(None, value));
        }
        Value::Object(map)
    }
}

impl<'de> serde::Deserialize<'de> for Style {
    /// What `Style::from_json` reads, straight from the deserializer: keys become `StyleKey`s as
    /// they are read and only each value passes through a `Value`.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Style, D::Error> {
        deserializer.deserialize_map(StyleVisitor)
    }
}

struct StyleVisitor;

impl<'de> serde::de::Visitor<'de> for StyleVisitor {
    type Value = Style;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a style object")
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Style, A::Error> {
        use serde::de::Error;
        let mut entries: Vec<(StyleKey, StyleValue)> =
            Vec::with_capacity(map.size_hint().unwrap_or(16));
        let mut host: Vec<(HostKey, StyleValue)> = Vec::new();
        while let Some(key) = map.next_key_seed(KeySeed)? {
            let key = match key {
                AnyKey::Style(key) => key,
                AnyKey::Host(key) => {
                    let value: Value = map.next_value()?;
                    host.push((key, typed::host(&value)));
                    continue;
                }
            };
            let value = match key.kind() {
                StyleValueKind::State | StyleValueKind::Style => map
                    .next_value::<Option<Style>>()?
                    .map_or(StyleValue::Null, StyleValue::Style),
                _ => {
                    let value: Value = map.next_value()?;
                    if value.is_null() {
                        StyleValue::Null
                    } else {
                        decode(key, &value, &|| key.name().to_owned()).map_err(A::Error::custom)?
                    }
                }
            };
            entries.push((key, value));
        }
        // A key written twice keeps its last value, as a JSON map does; `null` leaves it out.
        entries.reverse();
        entries.sort_by_key(|(key, _)| *key);
        entries.dedup_by_key(|(key, _)| *key);
        entries.retain(|(_, value)| !matches!(value, StyleValue::Null));
        host.reverse();
        host.sort_by_key(|(key, _)| *key);
        host.dedup_by_key(|(key, _)| *key);
        host.retain(|(_, value)| !matches!(value, StyleValue::Null));
        Ok(Style::from_parts(entries, host))
    }
}

/// A style object's key, read as a schema or host key without allocating.
struct KeySeed;

impl<'de> serde::de::DeserializeSeed<'de> for KeySeed {
    type Value = AnyKey;

    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<AnyKey, D::Error> {
        deserializer.deserialize_str(self)
    }
}

impl serde::de::Visitor<'_> for KeySeed {
    type Value = AnyKey;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a style key")
    }

    fn visit_str<E: serde::de::Error>(self, name: &str) -> Result<AnyKey, E> {
        AnyKey::from_name(name).ok_or_else(|| E::custom(format!("{name}: not a style key")))
    }
}

impl Tree for Value {
    const COERCE: Coerce = Coerce::Exact;
    type Members<'a> = Entries<'a>;

    #[inline]
    fn shape(&self) -> Shape<'_, Self> {
        match self {
            Value::Null => Shape::Null,
            Value::Bool(value) => Shape::Bool(*value),
            Value::Number(number) => Shape::Number(number.as_f64().unwrap_or(f64::NAN)),
            Value::String(text) => Shape::Str(text),
            Value::Array(items) => Shape::List(items),
            Value::Object(map) => Shape::Object(Entries(map.iter())),
        }
    }

    #[inline]
    fn member(&self, name: &str) -> Option<&Self> {
        self.as_object()?.get(name)
    }
}

pub(crate) struct Entries<'a>(serde_json::map::Iter<'a>);

impl<'a> Iterator for Entries<'a> {
    type Item = (&'a str, &'a Value);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|(name, value)| (name.as_str(), value))
    }
}

fn style_from_json(value: &Value, path: &str) -> Result<Style, JsonError> {
    let Value::Object(map) = value else {
        return Err(JsonError {
            path: path.to_owned(),
            message: "a style is an object".into(),
        });
    };
    let mut entries = Vec::with_capacity(map.len());
    let mut host = Vec::new();
    for (name, value) in map {
        // Built for an error or a nested style only.
        let here = || {
            if path.is_empty() {
                name.clone()
            } else {
                format!("{path}.{name}")
            }
        };
        let key = match AnyKey::from_name(name) {
            Some(AnyKey::Style(key)) => key,
            Some(AnyKey::Host(key)) => {
                if !value.is_null() {
                    host.push((key, typed::host(value)));
                }
                continue;
            }
            None => {
                return Err(JsonError {
                    path: here(),
                    message: "not a style key".into(),
                });
            }
        };
        if value.is_null() {
            continue;
        }
        entries.push((key, decode(key, value, &here)?));
    }
    // Typed already: `from_entries` would coerce strings again, with the loose rules.
    entries.sort_by_key(|(key, _)| *key);
    host.sort_by_key(|(key, _)| *key);
    Ok(Style::from_parts(entries, host))
}

impl StyleValue {
    /// `key`'s value from its JSON.
    pub fn from_json(key: StyleKey, value: &Value) -> Result<StyleValue, JsonError> {
        decode(key, value, &|| key.name().to_owned())
    }

    /// `key`'s value from a JSON string: `from_json` of `Value::String(text)`, without the `Value`.
    pub fn from_json_text(key: StyleKey, text: &str) -> StyleValue {
        typed_string(key, text, Coerce::Exact).unwrap_or_else(|| StyleValue::str(text))
    }

    /// The value's JSON as `key` holds it.
    pub fn to_json(&self, key: StyleKey) -> Value {
        encode(Some(key), self)
    }
}

fn decode(
    key: StyleKey,
    value: &Value,
    path: &dyn Fn() -> String,
) -> Result<StyleValue, JsonError> {
    match (value, key.kind()) {
        (Value::Object(_), StyleValueKind::State | StyleValueKind::Style) => {
            Ok(StyleValue::Style(style_from_json(value, &path())?))
        }
        _ => Ok(typed::value(key, value)),
    }
}

/// A number as JavaScript's `JSON.stringify` writes it, read back by serde_json: an integer
/// where it is one.
pub(crate) fn number_json(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        Value::Number(Number::from(value as i64))
    } else {
        Number::from_f64(value).map_or(Value::Null, Value::Number)
    }
}

fn encode(key: Option<StyleKey>, value: &StyleValue) -> Value {
    let key_or = key.unwrap_or(StyleKey::Width);
    match value {
        StyleValue::Null => Value::Null,
        StyleValue::Bool(value) => Value::Bool(*value),
        StyleValue::Number(value) => number_json(*value),
        StyleValue::Keyword(_)
        | StyleValue::Auto
        | StyleValue::Length(..)
        | StyleValue::Color(_)
        | StyleValue::Token(_)
        | StyleValue::Calc(_)
        | StyleValue::Str(_) => written(key_or, value).map_or(Value::Null, Value::String),
        StyleValue::Sides(sides) => {
            let mut map = Map::new();
            for (name, side) in [
                ("top", &sides.top),
                ("right", &sides.right),
                ("bottom", &sides.bottom),
                ("left", &sides.left),
            ] {
                if let Some(side) = side {
                    map.insert(name.into(), encode(key, side));
                }
            }
            Value::Object(map)
        }
        StyleValue::Corners(corners) => {
            let mut map = Map::new();
            for (name, corner) in [
                ("topLeft", &corners.top_left),
                ("topRight", &corners.top_right),
                ("bottomRight", &corners.bottom_right),
                ("bottomLeft", &corners.bottom_left),
            ] {
                if let Some(corner) = corner {
                    map.insert(name.into(), encode(key, corner));
                }
            }
            Value::Object(map)
        }
        StyleValue::Shadow(shadow) => shadow_json(shadow),
        StyleValue::Shadows(shadows) => Value::Array(shadows.iter().map(shadow_json).collect()),
        StyleValue::Transform(transform) => {
            let mut map = Map::new();
            for (name, field) in Transform::NAMES.iter().zip(transform.fields()) {
                if let Some(field) = field {
                    map.insert((*name).into(), number_json(field));
                }
            }
            Value::Object(map)
        }
        StyleValue::Gradient(gradient) => gradient_json(gradient),
        StyleValue::List(items) => {
            Value::Array(items.iter().map(|item| encode(None, item)).collect())
        }
        StyleValue::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|field| (field.name.to_string(), encode(None, &field.value)))
                .collect(),
        ),
        StyleValue::Style(style) => style.to_json(),
    }
}

fn shadow_json(shadow: &Shadow) -> Value {
    let mut map = Map::new();
    for (name, field) in [
        ("x", shadow.x),
        ("y", shadow.y),
        ("blur", shadow.blur),
        ("spread", shadow.spread),
    ] {
        if let Some(field) = field {
            map.insert(name.into(), number_json(field));
        }
    }
    map.insert("color".into(), encode(None, &shadow.color));
    if let Some(inset) = shadow.inset {
        map.insert("inset".into(), Value::Bool(inset));
    }
    Value::Object(map)
}

fn gradient_json(gradient: &Gradient) -> Value {
    let mut map = Map::new();
    let kind = match gradient.kind {
        GradientKind::Linear => "linear",
        GradientKind::Radial => "radial",
        GradientKind::Conic => "conic",
    };
    map.insert("type".into(), kind.into());
    if let Some(repeating) = gradient.repeating {
        map.insert("repeating".into(), repeating.into());
    }
    if let Some(angle) = gradient.angle {
        map.insert("angle".into(), number_json(angle));
    }
    if let Some(to) = &gradient.to {
        map.insert("to".into(), to.as_str().into());
    }
    if let Some(shape) = &gradient.shape {
        map.insert("shape".into(), shape.as_str().into());
    }
    if let Some(at) = &gradient.at {
        let mut centre = Map::new();
        if let Some(x) = &at.x {
            centre.insert("x".into(), encode(None, x));
        }
        if let Some(y) = &at.y {
            centre.insert("y".into(), encode(None, y));
        }
        if let Some(edge) = &at.x_edge {
            centre.insert("xEdge".into(), edge.as_str().into());
        }
        if let Some(edge) = &at.y_edge {
            centre.insert("yEdge".into(), edge.as_str().into());
        }
        map.insert("at".into(), Value::Object(centre));
    }
    if let Some(size) = &gradient.size {
        map.insert("size".into(), encode(None, size));
    }
    if let Some(from) = gradient.from {
        map.insert("from".into(), number_json(from));
    }
    let stops = gradient
        .stops
        .iter()
        .map(|stop| {
            if stop.bare {
                return encode(None, &stop.color);
            }
            let mut map = Map::new();
            map.insert("color".into(), encode(None, &stop.color));
            if let Some(offset) = &stop.offset {
                map.insert("offset".into(), encode(None, offset));
            }
            Value::Object(map)
        })
        .collect();
    map.insert("stops".into(), Value::Array(stops));
    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::STYLE_SCHEMA;
    use serde_json::json;

    /// Values native accepts for each kind of key, and more forms each takes.
    fn samples(key: StyleKey) -> Vec<Value> {
        let def = key.def();
        let mut out = match def.kind {
            StyleValueKind::Number => vec![json!(1.5), json!(0), json!(-3), json!(1e-7)],
            StyleValueKind::Length => vec![
                json!(4),
                json!("50%"),
                json!("auto"),
                json!("10vw"),
                json!("100dvh"),
                json!("33.333333333333336%"),
                json!(".5%"),
                json!("calc(100% - 32px)"),
            ],
            StyleValueKind::String => vec![json!("1"), json!("Inter, sans-serif")],
            StyleValueKind::Color => vec![
                json!("#123456"),
                json!("#12345678"),
                json!("#ABCDEF"),
                json!("#fff"),
                json!("currentColor"),
                json!("var(--primary)"),
                json!("var(--ring)/50"),
                json!("AccentColor"),
            ],
            StyleValueKind::Paint => vec![
                json!("#123456"),
                json!("linear-gradient(red, blue)"),
                json!({ "type": "linear", "angle": 90, "stops": ["#ff0000", { "color": "#0000ff", "offset": 0.5 }, { "color": "#00ff00", "offset": "10px" }] }),
                json!({ "type": "radial", "shape": "circle", "at": { "x": 0.5, "y": "10px", "xEdge": "right" }, "size": ["10px", "20%"], "repeating": true, "stops": ["red", "blue"] }),
                json!({ "type": "conic", "from": 45, "stops": [{ "color": "#fff", "offset": "90deg" }] }),
                json!({ "type": "linear", "unknown": 1, "stops": [] }),
            ],
            StyleValueKind::Bool => vec![json!(true), json!(false)],
            StyleValueKind::Enum => def.values.iter().map(|value| json!(value)).collect(),
            StyleValueKind::Insets | StyleValueKind::Paddings | StyleValueKind::Margins => vec![
                json!(4),
                json!("5%"),
                json!({ "top": 1, "left": "auto", "right": "10%" }),
                json!({ "top": 1, "middle": 2 }),
            ],
            StyleValueKind::Radius => vec![json!(4), json!({ "topLeft": 2, "bottomRight": "50%" })],
            StyleValueKind::Shadow => vec![
                json!({ "color": "#000" }),
                json!({ "x": 1, "y": 2, "blur": 3, "spread": -1, "color": "#00000080", "inset": true }),
                json!([{ "x": 0, "y": 4, "color": "var(--ring)" }, { "x": 1, "y": 1, "color": "#fff" }]),
                json!("0 1px 2px red"),
                json!({ "x": "1px", "color": "#000" }),
            ],
            StyleValueKind::Transform => vec![
                json!({ "x": 1 }),
                json!({ "xPercent": -50, "rotate": 45, "scaleX": 1.5, "originY": 0 }),
                json!("translateY(-2px)"),
                json!({ "z": 1 }),
            ],
            StyleValueKind::Array => vec![
                json!([1, 2]),
                json!(["#ff0000", { "type": "linear", "stops": ["red"] }]),
            ],
            StyleValueKind::Object => vec![
                json!({}),
                json!({ "opacity": { "duration": 200, "easing": "easeOut" } }),
                json!({ "blur": 12, "saturate": 1.6, "filter": [{ "grayscale": 1 }] }),
                json!({ "top": "#ff0000", "left": "var(--border)" }),
            ],
            StyleValueKind::Mixed => vec![
                json!("1"),
                json!(2),
                json!(true),
                json!("20px"),
                json!("auto"),
                json!("repeat(auto-fill, minmax(176px, 1fr))"),
                json!({ "blur": 4, "dropShadow": { "x": 1, "y": 2, "color": "currentColor" } }),
                json!([{ "grayscale": 1 }, { "blur": 2 }]),
            ],
            StyleValueKind::State | StyleValueKind::Style => vec![
                json!({ "opacity": 0.5 }),
                json!({ "background": "var(--muted)", "boxShadow": [{ "x": 0, "y": 1, "color": "#000" }], "transform": { "scale": 1.02 } }),
            ],
        };
        out.push(json!(null));
        out
    }

    #[test]
    fn every_schema_key_round_trips_losslessly() {
        let mut all = Map::new();
        for def in STYLE_SCHEMA {
            for sample in samples(def.key) {
                let style = Style::from_json(&json!({ def.name: sample })).expect(def.name);
                let expected = if sample.is_null() {
                    json!({})
                } else {
                    json!({ def.name: sample })
                };
                assert_eq!(style.to_json(), expected, "{}: {sample}", def.name);
                assert_eq!(
                    Style::from_json(&style.to_json()).unwrap(),
                    style,
                    "{}",
                    def.name
                );
                all.insert(def.name.into(), sample);
            }
        }
        let style = Style::from_json(&Value::Object(all.clone())).unwrap();
        assert_eq!(
            Style::from_json_str(&Value::Object(all.clone()).to_string()).unwrap(),
            style
        );
        all.retain(|_, value| !value.is_null());
        assert_eq!(style.to_json(), Value::Object(all));
    }

    #[test]
    fn text_reads_as_its_value_does() {
        let text = r##"{"padding":{"top":8,"left":16},"background":"#18181b","hover":{"background":"#27272a"},
            "focusVisible":null,"opacity":0.5,"opacity":0.75,"radius":6,"radius":null}"##;
        let value: Value = serde_json::from_str(text).unwrap();
        let style = Style::from_json_str(text).unwrap();
        assert_eq!(style, Style::from_json(&value).unwrap());
        assert_eq!(
            style.get(StyleKey::Opacity),
            Some(&StyleValue::Number(0.75))
        );
        assert_eq!(style.get(StyleKey::Radius), None);
        assert!(
            Style::from_json_str(r#"{"hover":{"nope":1}}"#)
                .unwrap_err()
                .message
                .contains("nope: not a style key")
        );
    }

    #[test]
    fn typed_forms_are_chosen_where_exact() {
        let style = Style::from_json(&json!({
            "width": "50%",
            "background": "#ff0000",
            "foreground": "#FF0000",
            "align": "center",
            "padding": { "top": 4, "left": "auto" },
            "boxShadow": [{ "x": 1, "y": 2, "color": "var(--ring)" }],
            "hover": { "opacity": 0.5 },
        }))
        .unwrap();
        assert!(matches!(
            style.get(StyleKey::Width),
            Some(StyleValue::Length(..))
        ));
        assert!(matches!(
            style.get(StyleKey::Background),
            Some(StyleValue::Color(_))
        ));
        assert!(matches!(
            style.get(StyleKey::Foreground),
            Some(StyleValue::Str(_))
        ));
        assert_eq!(style.get(StyleKey::Align), Some(&StyleValue::Keyword(1)));
        assert!(matches!(
            style.get(StyleKey::Padding),
            Some(StyleValue::Sides(_))
        ));
        assert!(matches!(
            style.get(StyleKey::BoxShadow),
            Some(StyleValue::Shadows(_))
        ));
        assert!(matches!(
            style.get(StyleKey::Hover),
            Some(StyleValue::Style(_))
        ));
    }

    #[test]
    fn unknown_keys_are_errors() {
        assert_eq!(
            Style::from_json(&json!({ "hover": { "nope": 1 } })),
            Err(JsonError {
                path: "hover.nope".into(),
                message: "not a style key".into()
            })
        );
    }

    #[test]
    fn host_keys_read_and_write_as_tsx_writes_them() {
        let value = json!({ "padding": 4, "inline": "block", "overflowX": "auto", "content": "\"\"", "objectFit": "cover",
            "overflow": "auto", "position": "static", "animation": "spin 1s", "hover": { "opacity": 0.5 } });
        let style = Style::from_json(&value).unwrap();
        assert_eq!(
            style
                .get_host(crate::HostKey::Inline)
                .and_then(StyleValue::as_str),
            Some("block")
        );
        assert_eq!(style.to_json(), value);
        assert_eq!(Style::from_json_str(&value.to_string()).unwrap(), style);
        assert_eq!(style.without_host().to_json().get("inline"), None);
    }
}
