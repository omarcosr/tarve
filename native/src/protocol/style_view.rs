//! Style values read as the protocol's JSON reads them (`serde_json::Value`'s questions), from the
//! typed values a node holds (`tarve_style::Style`), without building JSON: a key reads the same
//! whichever host gave it (JSON, wire or a Rust app). Hot readers (layout's lengths, paint's
//! colours) match the typed value itself; this view serves the rest. Tests read JSON through it too
//! (`View::Json`), to compare.
#[cfg(test)]
use serde_json::Value;
use std::borrow::Cow;
use tarve_style::{
    GradientCentre, GradientKind, GradientStop, Rgba, Shadow, Style, StyleKey, StyleValue,
    Transform, write_js_number,
};

/// A style value as JSON reads it.
#[derive(Clone, Copy, Debug)]
pub(crate) enum View<'a> {
    /// Absent or `null`.
    Null,
    /// A value under `key`: a keyword is named by the key's values.
    Value(&'a StyleValue, Option<StyleKey>),
    Number(f64),
    Bool(bool),
    Text(&'a str),
    Shadow(&'a Shadow),
    Centre(&'a GradientCentre),
    Stops(&'a [GradientStop]),
    Stop(&'a GradientStop),
    /// A JSON value, which tests compare with.
    #[cfg(test)]
    Json(&'a Value),
}

/// Reads style keys as JSON reads them: a node's or a text run's typed style (a JSON object in tests).
pub(crate) trait StyleRead {
    /// `key`'s value; absent reads as null, as a JSON object's index does.
    fn at(&self, key: StyleKey) -> View<'_>;
    /// `key`'s value; `None` when absent, as a JSON object's `get` does.
    fn field_of(&self, key: StyleKey) -> Option<View<'_>>;
}

impl StyleRead for Style {
    #[inline]
    fn at(&self, key: StyleKey) -> View<'_> {
        self.field_of(key).unwrap_or(View::Null)
    }

    #[inline]
    fn field_of(&self, key: StyleKey) -> Option<View<'_>> {
        self.get(key).map(|value| View::Value(value, Some(key)))
    }
}

#[cfg(test)]
impl StyleRead for Value {
    #[inline]
    fn at(&self, key: StyleKey) -> View<'_> {
        self.field_of(key).unwrap_or(View::Null)
    }

    #[inline]
    fn field_of(&self, key: StyleKey) -> Option<View<'_>> {
        self.get(key.name()).map(View::Json)
    }
}

/// The JSON string a typed value stands for (`None` for a value that is no string): what the
/// value was read from, as the readers type a string only where its typed form writes it back.
pub(crate) fn text_of(value: &StyleValue, key: Option<StyleKey>) -> Option<Cow<'_, str>> {
    Some(match value {
        StyleValue::Str(text) => Cow::Borrowed(text.as_str()),
        StyleValue::Keyword(_) => Cow::Borrowed(value.keyword(key?)?),
        StyleValue::Auto => Cow::Borrowed("auto"),
        StyleValue::Length(number, unit) => {
            let mut text = String::new();
            write_js_number(&mut text, *number);
            text.push_str(unit.suffix());
            Cow::Owned(text)
        }
        StyleValue::Color(color) => Cow::Owned(color.to_hex()),
        StyleValue::Token(token) => Cow::Owned(tarve_style::theme::token_text(*token)),
        StyleValue::Calc(calc) => Cow::Owned(tarve_style::css::calc_text(calc)),
        _ => return None,
    })
}

fn gradient_kind(kind: GradientKind) -> &'static str {
    match kind {
        GradientKind::Linear => "linear",
        GradientKind::Radial => "radial",
        GradientKind::Conic => "conic",
    }
}

impl<'a> View<'a> {
    /// `key`'s value (`None`: absent).
    #[inline]
    pub(crate) fn of(value: Option<&'a StyleValue>, key: StyleKey) -> Self {
        value.map_or(View::Null, |value| View::Value(value, Some(key)))
    }

    /// The typed value behind the view, if it is one.
    #[inline]
    pub(crate) fn value(self) -> Option<&'a StyleValue> {
        match self {
            View::Value(value, _) => Some(value),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn is_null(self) -> bool {
        match self {
            View::Null | View::Value(StyleValue::Null, _) => true,
            #[cfg(test)]
            View::Json(value) => value.is_null(),
            _ => false,
        }
    }

    #[inline]
    pub(crate) fn as_f64(self) -> Option<f64> {
        match self {
            View::Number(number) | View::Value(&StyleValue::Number(number), _) => Some(number),
            #[cfg(test)]
            View::Json(value) => value.as_f64(),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn as_bool(self) -> Option<bool> {
        match self {
            View::Bool(value) | View::Value(&StyleValue::Bool(value), _) => Some(value),
            #[cfg(test)]
            View::Json(value) => value.as_bool(),
            _ => None,
        }
    }

    /// The text of a string without building one: a free string, a keyword or `auto`. A typed
    /// string (a colour, a length, a token) reads as `None` here; `text` gives its text.
    #[inline]
    pub(crate) fn as_str(self) -> Option<&'a str> {
        match self {
            View::Text(text) => Some(text),
            View::Value(StyleValue::Str(text), _) => Some(text.as_str()),
            View::Value(value @ StyleValue::Keyword(_), key) => value.keyword(key?),
            View::Value(StyleValue::Auto, _) => Some("auto"),
            View::Stop(stop) if stop.bare => View::Value(&stop.color, None).as_str(),
            #[cfg(test)]
            View::Json(value) => value.as_str(),
            _ => None,
        }
    }

    /// The string as JSON holds it, typed strings written back as their text.
    pub(crate) fn text(self) -> Option<Cow<'a, str>> {
        match self {
            View::Text(text) => Some(Cow::Borrowed(text)),
            View::Value(value, key) => text_of(value, key),
            View::Stop(stop) if stop.bare => text_of(&stop.color, None),
            #[cfg(test)]
            View::Json(value) => value.as_str().map(Cow::Borrowed),
            _ => None,
        }
    }

    /// Whether the value is the string `text`, as JSON's `value == "text"`.
    pub(crate) fn is_str(self, text: &str) -> bool {
        match self.as_str() {
            Some(own) => own == text,
            None => self.text().is_some_and(|own| own == text),
        }
    }

    /// A colour as the readers type an exact `#rrggbb` / `#rrggbbaa`.
    #[inline]
    pub(crate) fn as_rgba(self) -> Option<Rgba> {
        match self {
            View::Value(&StyleValue::Color(color), _) => Some(color),
            _ => None,
        }
    }

    pub(crate) fn is_string(self) -> bool {
        match self {
            View::Text(_) => true,
            View::Value(value, _) => matches!(
                value,
                StyleValue::Str(_)
                    | StyleValue::Keyword(_)
                    | StyleValue::Auto
                    | StyleValue::Length(..)
                    | StyleValue::Color(_)
                    | StyleValue::Token(_)
                    | StyleValue::Calc(_)
            ),
            View::Stop(stop) => stop.bare,
            #[cfg(test)]
            View::Json(value) => value.is_string(),
            _ => false,
        }
    }

    #[inline]
    pub(crate) fn is_number(self) -> bool {
        match self {
            View::Number(_) | View::Value(StyleValue::Number(_), _) => true,
            #[cfg(test)]
            View::Json(value) => value.is_number(),
            _ => false,
        }
    }

    pub(crate) fn is_object(self) -> bool {
        match self {
            View::Value(value, _) => matches!(
                value,
                StyleValue::Sides(_)
                    | StyleValue::Corners(_)
                    | StyleValue::Shadow(_)
                    | StyleValue::Transform(_)
                    | StyleValue::Gradient(_)
                    | StyleValue::Object(_)
                    | StyleValue::Style(_)
            ),
            View::Shadow(_) | View::Centre(_) => true,
            View::Stop(stop) => !stop.bare,
            #[cfg(test)]
            View::Json(value) => value.is_object(),
            _ => false,
        }
    }

    /// The field `name` of an object, as JSON's `value[name]` (null when absent).
    #[inline]
    pub(crate) fn get(self, name: &str) -> View<'a> {
        self.field(name).unwrap_or(View::Null)
    }

    /// The field `name` of an object, as JSON's `value.get(name)`.
    pub(crate) fn field(self, name: &str) -> Option<View<'a>> {
        match self {
            View::Value(value, key) => match value {
                StyleValue::Object(fields) => fields
                    .iter()
                    .find(|field| field.name.as_str() == name)
                    .map(|field| View::Value(&field.value, None)),
                StyleValue::Sides(sides) => match name {
                    "top" => sides.top.as_ref(),
                    "right" => sides.right.as_ref(),
                    "bottom" => sides.bottom.as_ref(),
                    "left" => sides.left.as_ref(),
                    _ => None,
                }
                .map(|side| View::Value(side, key)),
                StyleValue::Corners(corners) => match name {
                    "topLeft" => corners.top_left.as_ref(),
                    "topRight" => corners.top_right.as_ref(),
                    "bottomRight" => corners.bottom_right.as_ref(),
                    "bottomLeft" => corners.bottom_left.as_ref(),
                    _ => None,
                }
                .map(|corner| View::Value(corner, key)),
                StyleValue::Shadow(shadow) => View::Shadow(shadow).field(name),
                StyleValue::Transform(transform) => Transform::NAMES
                    .iter()
                    .position(|known| *known == name)
                    .and_then(|index| transform.fields()[index])
                    .map(View::Number),
                StyleValue::Gradient(gradient) => match name {
                    "type" => Some(View::Text(gradient_kind(gradient.kind))),
                    "repeating" => gradient.repeating.map(View::Bool),
                    "angle" => gradient.angle.map(View::Number),
                    "to" => gradient.to.as_deref().map(View::Text),
                    "shape" => gradient.shape.as_deref().map(View::Text),
                    "at" => gradient.at.as_ref().map(View::Centre),
                    "size" => gradient.size.as_ref().map(|size| View::Value(size, None)),
                    "from" => gradient.from.map(View::Number),
                    "stops" => Some(View::Stops(gradient.stops.as_slice())),
                    _ => None,
                },
                StyleValue::Style(style) => {
                    let key = StyleKey::from_name(name)?;
                    style.get(key).map(|value| View::Value(value, Some(key)))
                }
                _ => None,
            },
            View::Shadow(shadow) => match name {
                "x" => shadow.x.map(View::Number),
                "y" => shadow.y.map(View::Number),
                "blur" => shadow.blur.map(View::Number),
                "spread" => shadow.spread.map(View::Number),
                "color" => Some(View::Value(&shadow.color, None)),
                "inset" => shadow.inset.map(View::Bool),
                _ => None,
            },
            View::Centre(centre) => match name {
                "x" => centre.x.as_ref().map(|x| View::Value(x, None)),
                "y" => centre.y.as_ref().map(|y| View::Value(y, None)),
                "xEdge" => centre.x_edge.as_deref().map(View::Text),
                "yEdge" => centre.y_edge.as_deref().map(View::Text),
                _ => None,
            },
            View::Stop(stop) if !stop.bare => match name {
                "color" => Some(View::Value(&stop.color, None)),
                "offset" => stop.offset.as_ref().map(|offset| View::Value(offset, None)),
                _ => None,
            },
            #[cfg(test)]
            View::Json(value) => value.get(name).map(View::Json),
            _ => None,
        }
    }

    /// The items of an array, as JSON's `as_array`.
    pub(crate) fn as_array(self) -> Option<Items<'a>> {
        Some(match self {
            View::Value(StyleValue::List(items), _) => Items::Values(items.iter()),
            View::Value(StyleValue::Shadows(shadows), _) => Items::Shadows(shadows.iter()),
            View::Stops(stops) => Items::Stops(stops.iter()),
            #[cfg(test)]
            View::Json(Value::Array(items)) => Items::Json(items.iter()),
            _ => return None,
        })
    }

    /// The items of an array; none for anything else.
    #[inline]
    pub(crate) fn items(self) -> Items<'a> {
        self.as_array()
            .unwrap_or_else(|| Items::Values(<&[StyleValue]>::default().iter()))
    }

    /// The fields of an object by name, as a JSON object (ordered by name) lists them.
    pub(crate) fn entries(self) -> Option<Entries<'a>> {
        let owned = |mut fields: Vec<(&'a str, View<'a>)>| {
            fields.sort_by_key(|(name, _)| *name);
            Entries::Owned(fields.into_iter())
        };
        Some(match self {
            View::Value(StyleValue::Object(fields), _) => Entries::Fields(fields.iter()),
            View::Value(StyleValue::Transform(transform), _) => owned(
                Transform::NAMES
                    .iter()
                    .zip(transform.fields())
                    .filter_map(|(name, field)| Some((*name, View::Number(field?))))
                    .collect(),
            ),
            View::Value(StyleValue::Style(style), _) => owned(
                style
                    .iter()
                    .map(|(key, value)| (key.name(), View::Value(value, Some(key))))
                    .collect(),
            ),
            #[cfg(test)]
            View::Json(Value::Object(map)) => Entries::Json(map.iter()),
            view @ (View::Value(..) | View::Shadow(_) | View::Centre(_) | View::Stop(_)) => {
                const NAMES: &[&str] = &[
                    "angle",
                    "at",
                    "blur",
                    "bottom",
                    "bottomLeft",
                    "bottomRight",
                    "color",
                    "from",
                    "inset",
                    "left",
                    "offset",
                    "repeating",
                    "right",
                    "shape",
                    "size",
                    "spread",
                    "stops",
                    "to",
                    "top",
                    "topLeft",
                    "topRight",
                    "type",
                    "x",
                    "xEdge",
                    "y",
                    "yEdge",
                ];
                if !view.is_object() {
                    return None;
                }
                Entries::Owned(
                    NAMES
                        .iter()
                        .filter_map(|name| Some((*name, view.field(name)?)))
                        .collect::<Vec<_>>()
                        .into_iter(),
                )
            }
            _ => return None,
        })
    }
}

/// The items of an array view.
pub(crate) enum Items<'a> {
    Values(std::slice::Iter<'a, StyleValue>),
    Shadows(std::slice::Iter<'a, Shadow>),
    Stops(std::slice::Iter<'a, GradientStop>),
    #[cfg(test)]
    Json(std::slice::Iter<'a, Value>),
}

impl<'a> Iterator for Items<'a> {
    type Item = View<'a>;

    #[inline]
    fn next(&mut self) -> Option<View<'a>> {
        Some(match self {
            Items::Values(items) => View::Value(items.next()?, None),
            Items::Shadows(items) => View::Shadow(items.next()?),
            Items::Stops(items) => View::Stop(items.next()?),
            #[cfg(test)]
            Items::Json(items) => View::Json(items.next()?),
        })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Items::Values(items) => items.size_hint(),
            Items::Shadows(items) => items.size_hint(),
            Items::Stops(items) => items.size_hint(),
            #[cfg(test)]
            Items::Json(items) => items.size_hint(),
        }
    }
}

impl ExactSizeIterator for Items<'_> {}

impl DoubleEndedIterator for Items<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        Some(match self {
            Items::Values(items) => View::Value(items.next_back()?, None),
            Items::Shadows(items) => View::Shadow(items.next_back()?),
            Items::Stops(items) => View::Stop(items.next_back()?),
            #[cfg(test)]
            Items::Json(items) => View::Json(items.next_back()?),
        })
    }
}

/// The fields of an object view.
pub(crate) enum Entries<'a> {
    Fields(std::slice::Iter<'a, tarve_style::Field>),
    #[cfg(test)]
    Json(serde_json::map::Iter<'a>),
    Owned(std::vec::IntoIter<(&'a str, View<'a>)>),
}

impl<'a> Iterator for Entries<'a> {
    type Item = (&'a str, View<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Entries::Fields(fields) => fields
                .next()
                .map(|field| (field.name.as_str(), View::Value(&field.value, None))),
            #[cfg(test)]
            Entries::Json(map) => map
                .next()
                .map(|(name, value)| (name.as_str(), View::Json(value))),
            Entries::Owned(fields) => fields.next(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Every question JSON code asks reads the same of the typed value as of the JSON it came from.
    fn same(key: StyleKey, json: &Value) {
        let typed = StyleValue::from_json(key, json).unwrap();
        compare(View::Value(&typed, Some(key)), View::Json(json), key.name());
    }

    fn compare(typed: View<'_>, json: View<'_>, path: &str) {
        assert_eq!(typed.is_null(), json.is_null(), "{path}");
        assert_eq!(typed.as_f64(), json.as_f64(), "{path}");
        assert_eq!(typed.as_bool(), json.as_bool(), "{path}");
        assert_eq!(typed.text(), json.text(), "{path}");
        assert_eq!(typed.is_string(), json.is_string(), "{path}");
        assert_eq!(typed.is_number(), json.is_number(), "{path}");
        assert_eq!(typed.is_object(), json.is_object(), "{path}");
        assert_eq!(
            typed.as_array().is_some(),
            json.as_array().is_some(),
            "{path}"
        );
        if let (Some(a), Some(b)) = (typed.entries(), json.entries()) {
            let a: Vec<_> = a.collect();
            let b: Vec<_> = b.collect();
            assert_eq!(
                a.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
                b.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
                "{path}"
            );
            for ((name, a), (_, b)) in a.into_iter().zip(b) {
                compare(a, b, &format!("{path}.{name}"));
                assert!(typed.field(name).is_some(), "{path}.{name}");
            }
        } else {
            assert_eq!(
                typed.entries().is_some(),
                json.entries().is_some(),
                "{path}"
            );
        }
        assert!(typed.field("nope").is_none(), "{path}");
        assert_eq!(typed.items().len(), json.items().len(), "{path}");
        for (index, (a, b)) in typed.items().zip(json.items()).enumerate() {
            compare(a, b, &format!("{path}[{index}]"));
        }
    }

    #[test]
    fn typed_values_read_as_their_json() {
        for (key, value) in [
            (StyleKey::Width, json!("50%")),
            (StyleKey::Width, json!("calc(100% - 32px)")),
            (StyleKey::Width, json!("auto")),
            (StyleKey::Width, json!(12.5)),
            (StyleKey::Background, json!("#ff000080")),
            (StyleKey::Background, json!("#FFF")),
            (StyleKey::Background, json!("var(--primary)/50")),
            (
                StyleKey::Background,
                json!({ "type": "radial", "shape": "circle", "at": { "x": 0.5, "y": "10px", "xEdge": "right" }, "size": ["10px", "20%"], "repeating": true, "stops": ["red", { "color": "#0000ff", "offset": 0.5 }] }),
            ),
            (StyleKey::Display, json!("grid")),
            (StyleKey::Display, json!("bogus")),
            (StyleKey::Padding, json!({ "top": 1, "left": "5%" })),
            (StyleKey::Margin, json!({ "top": "auto", "middle": 2 })),
            (
                StyleKey::Radius,
                json!({ "topLeft": 2, "bottomRight": "50%" }),
            ),
            (
                StyleKey::BoxShadow,
                json!([{ "x": 1, "y": 2, "blur": 3, "color": "#00000080", "inset": true }]),
            ),
            (StyleKey::BoxShadow, json!({ "x": "1px", "color": "#000" })),
            (
                StyleKey::Transform,
                json!({ "xPercent": -50, "rotate": 45, "scaleX": 1.5, "originY": 0 }),
            ),
            (
                StyleKey::Transition,
                json!({ "opacity": { "duration": 200, "easing": "easeOut" } }),
            ),
            (
                StyleKey::Filter,
                json!([{ "grayscale": 1 }, { "dropShadow": { "x": 1, "color": "#ff0000" } }]),
            ),
            (
                StyleKey::Hover,
                json!({ "opacity": 0.5, "display": "none" }),
            ),
            (StyleKey::LineHeight, json!("20px")),
            (StyleKey::Group, json!(true)),
        ] {
            same(key, &value);
        }
    }
}
