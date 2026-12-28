//! Object and list literals typed for their key (`{ top: 20 }` under `padding` is `Sides`): the
//! one implementation behind the JSON reader (`json`, over `serde_json::Value`) and
//! [`StyleValue::typed`] (over a `StyleValue` of `Object`s and `List`s, as the `view!` macro writes
//! literals).
use crate::{
    AnyKey, Corners, Field, Gradient, GradientCentre, GradientKind, GradientStop, List, Shadow,
    Shared, Sides, StyleKey, StyleValue, StyleValueKind, Text, Transform,
    convert::{Coerce, typed_string},
};

/// A literal value read as a tree of names and leaves.
pub(crate) trait Tree: Sized {
    /// How its strings become typed.
    const COERCE: Coerce;
    type Members<'a>: Iterator<Item = (&'a str, &'a Self)>
    where
        Self: 'a;

    fn shape(&self) -> Shape<'_, Self>;

    /// An object's member `name`.
    fn member(&self, name: &str) -> Option<&Self>;
}

pub(crate) enum Shape<'a, T: Tree> {
    Null,
    Bool(bool),
    Number(f64),
    Str(&'a str),
    Object(T::Members<'a>),
    List(&'a [T]),
    /// A leaf of a `StyleValue` tree that is typed already.
    Typed(&'a StyleValue),
}

impl Tree for StyleValue {
    const COERCE: Coerce = Coerce::Loose;
    type Members<'a> = Fields<'a>;

    #[inline]
    fn shape(&self) -> Shape<'_, Self> {
        match self {
            StyleValue::Null => Shape::Null,
            StyleValue::Bool(value) => Shape::Bool(*value),
            StyleValue::Number(value) => Shape::Number(*value),
            StyleValue::Str(text) => Shape::Str(text.as_str()),
            StyleValue::Object(fields) => Shape::Object(Fields(fields.iter())),
            StyleValue::List(items) => Shape::List(items),
            other => Shape::Typed(other),
        }
    }

    #[inline]
    fn member(&self, name: &str) -> Option<&Self> {
        match self {
            StyleValue::Object(fields) => fields
                .iter()
                .find(|field| field.name.as_str() == name)
                .map(|field| &field.value),
            _ => None,
        }
    }
}

pub(crate) struct Fields<'a>(std::slice::Iter<'a, Field>);

impl<'a> Iterator for Fields<'a> {
    type Item = (&'a str, &'a StyleValue);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.0
            .next()
            .map(|field| (field.name.as_str(), &field.value))
    }
}

impl StyleValue {
    /// `key`'s value for a literal: a string, number or bool, or an `Object` / `List` of them,
    /// typed as the JSON reader types the same JSON (`{ top: 20 }` under `padding` is `Sides`,
    /// `{ topLeft: 9 }` under `radius` `Corners`; a shadow object or list, a transform, a gradient)
    /// and its strings as [`StyleValue::coerce`] types them. What has no typed form keeps its
    /// shape, strings inside typed as colours or lengths where they are one. A state or variant
    /// key's object is a nested style, the caller's to build: it comes back as an `Object`.
    pub fn typed(&self, key: impl Into<AnyKey>) -> StyleValue {
        any(key.into(), self)
    }
}

pub(crate) fn any<T: Tree>(key: AnyKey, tree: &T) -> StyleValue {
    match key {
        AnyKey::Style(key) => value(key, tree),
        AnyKey::Host(_) => host(tree),
    }
}

/// A host key's value: strings stay strings.
pub(crate) fn host<T: Tree>(tree: &T) -> StyleValue {
    match tree.shape() {
        Shape::Str(text) => StyleValue::str(text),
        _ => generic(tree),
    }
}

/// A schema key's value.
pub(crate) fn value<T: Tree>(key: StyleKey, tree: &T) -> StyleValue {
    let kind = key.kind();
    match tree.shape() {
        Shape::Str(text) => {
            typed_string(key, text, T::COERCE).unwrap_or_else(|| StyleValue::str(text))
        }
        Shape::Object(members) => match kind {
            StyleValueKind::Insets | StyleValueKind::Paddings | StyleValueKind::Margins => {
                sides::<T>(key, members).map_or_else(
                    || generic(tree),
                    |sides| StyleValue::Sides(Shared::new(sides)),
                )
            }
            StyleValueKind::Radius => corners::<T>(key, members).map_or_else(
                || generic(tree),
                |corners| StyleValue::Corners(Shared::new(corners)),
            ),
            StyleValueKind::Shadow => shadow::<T>(members).map_or_else(
                || generic(tree),
                |shadow| StyleValue::Shadow(Shared::new(shadow)),
            ),
            StyleValueKind::Transform => transform::<T>(members).map_or_else(
                || generic(tree),
                |transform| StyleValue::Transform(Shared::new(transform)),
            ),
            StyleValueKind::Paint => gradient(tree).map_or_else(
                || generic(tree),
                |gradient| StyleValue::Gradient(Shared::new(gradient)),
            ),
            _ => generic(tree),
        },
        Shape::List(items) => match kind {
            StyleValueKind::Shadow => items
                .iter()
                .map(|item| match item.shape() {
                    Shape::Object(members) => shadow::<T>(members),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
                .map_or_else(
                    || generic(tree),
                    |shadows| StyleValue::Shadows(List::new(shadows)),
                ),
            _ => StyleValue::List(items.iter().map(layer).collect()),
        },
        _ => generic(tree),
    }
}

/// An item of a list (`backgroundLayers`, `filter`, `transformMatrix`): a gradient object is typed.
fn layer<T: Tree>(tree: &T) -> StyleValue {
    match tree.shape() {
        Shape::Object(_) => gradient(tree).map_or_else(
            || generic(tree),
            |gradient| StyleValue::Gradient(Shared::new(gradient)),
        ),
        _ => generic(tree),
    }
}

/// A value by its shape alone: strings typed as `generic_string` types them.
fn generic<T: Tree>(tree: &T) -> StyleValue {
    match tree.shape() {
        Shape::Null => StyleValue::Null,
        Shape::Bool(value) => StyleValue::Bool(value),
        Shape::Number(value) => StyleValue::Number(value),
        Shape::Str(text) => generic_string::<T>(text),
        Shape::List(items) => StyleValue::List(items.iter().map(generic).collect()),
        Shape::Object(members) => StyleValue::Object(
            members
                .map(|(name, value)| Field {
                    name: Text::new(name),
                    value: generic(value),
                })
                .collect(),
        ),
        Shape::Typed(value) => value.clone(),
    }
}

/// A string in a structured value: typed as a colour key or a length key would type it.
fn generic_string<T: Tree>(text: &str) -> StyleValue {
    typed_string(StyleKey::OutlineColor, text, T::COERCE)
        .or_else(|| typed_string(StyleKey::Width, text, T::COERCE))
        .unwrap_or_else(|| StyleValue::str(text))
}

fn number<T: Tree>(tree: &T) -> Option<f64> {
    match tree.shape() {
        Shape::Number(value) => Some(value),
        _ => None,
    }
}

fn boolean<T: Tree>(tree: &T) -> Option<bool> {
    match tree.shape() {
        Shape::Bool(value) => Some(value),
        _ => None,
    }
}

fn string<T: Tree>(tree: &T) -> Option<&str> {
    match tree.shape() {
        Shape::Str(text) => Some(text),
        _ => None,
    }
}

fn text<T: Tree>(tree: &T) -> Option<Text> {
    string(tree).map(Text::new)
}

fn sides<'a, T: Tree + 'a>(key: StyleKey, members: T::Members<'a>) -> Option<Sides> {
    let mut sides = Sides::default();
    for (name, value) in members {
        let slot = match name {
            "top" => &mut sides.top,
            "right" => &mut sides.right,
            "bottom" => &mut sides.bottom,
            "left" => &mut sides.left,
            _ => return None,
        };
        *slot = Some(side(key, value)?);
    }
    Some(sides)
}

fn side<T: Tree>(key: StyleKey, tree: &T) -> Option<StyleValue> {
    match tree.shape() {
        Shape::Number(value) => Some(StyleValue::Number(value)),
        Shape::Str(text) => {
            Some(typed_string(key, text, T::COERCE).unwrap_or_else(|| StyleValue::str(text)))
        }
        _ => None,
    }
}

fn corners<'a, T: Tree + 'a>(key: StyleKey, members: T::Members<'a>) -> Option<Corners> {
    let mut corners = Corners::default();
    for (name, value) in members {
        let slot = match name {
            "topLeft" => &mut corners.top_left,
            "topRight" => &mut corners.top_right,
            "bottomRight" => &mut corners.bottom_right,
            "bottomLeft" => &mut corners.bottom_left,
            _ => return None,
        };
        *slot = Some(side(key, value)?);
    }
    Some(corners)
}

fn shadow<'a, T: Tree + 'a>(members: T::Members<'a>) -> Option<Shadow> {
    let mut shadow = Shadow {
        x: None,
        y: None,
        blur: None,
        spread: None,
        color: StyleValue::Null,
        inset: None,
    };
    for (name, value) in members {
        match name {
            "x" => shadow.x = Some(number(value)?),
            "y" => shadow.y = Some(number(value)?),
            "blur" => shadow.blur = Some(number(value)?),
            "spread" => shadow.spread = Some(number(value)?),
            "inset" => shadow.inset = Some(boolean(value)?),
            "color" => shadow.color = color(value)?,
            _ => return None,
        }
    }
    (shadow.color != StyleValue::Null).then_some(shadow)
}

/// A colour string of a structured value.
fn color<T: Tree>(tree: &T) -> Option<StyleValue> {
    let text = string(tree)?;
    Some(
        typed_string(StyleKey::OutlineColor, text, T::COERCE)
            .unwrap_or_else(|| StyleValue::str(text)),
    )
}

fn transform<'a, T: Tree + 'a>(members: T::Members<'a>) -> Option<Transform> {
    let mut transform = Transform::default();
    for (name, value) in members {
        *transform.field_mut(name)? = Some(number(value)?);
    }
    Some(transform)
}

/// A gradient length or offset: a number, or `Npx` / `N%` (an angle for conic stops).
fn offset<T: Tree>(tree: &T) -> Option<StyleValue> {
    match tree.shape() {
        Shape::Number(value) => Some(StyleValue::Number(value)),
        Shape::Str(text) => Some(generic_string::<T>(text)),
        _ => None,
    }
}

fn gradient<T: Tree>(tree: &T) -> Option<Gradient> {
    let kind = match string(tree.member("type")?)? {
        "linear" => GradientKind::Linear,
        "radial" => GradientKind::Radial,
        "conic" => GradientKind::Conic,
        _ => return None,
    };
    let Shape::Object(members) = tree.shape() else {
        return None;
    };
    let mut gradient = Gradient {
        kind,
        repeating: None,
        angle: None,
        to: None,
        shape: None,
        at: None,
        size: None,
        from: None,
        stops: List::new(Vec::new()),
    };
    let mut stops = None;
    for (name, value) in members {
        match name {
            "type" => {}
            "repeating" => gradient.repeating = Some(boolean(value)?),
            "angle" => gradient.angle = Some(number(value)?),
            "to" => gradient.to = Some(text(value)?),
            "shape" => gradient.shape = Some(text(value)?),
            "from" => gradient.from = Some(number(value)?),
            "at" => gradient.at = Some(centre(value)?),
            "size" => {
                gradient.size = Some(match value.shape() {
                    Shape::List(items) if items.len() == 2 => {
                        StyleValue::List(items.iter().map(offset).collect::<Option<List<_>>>()?)
                    }
                    _ => offset(value)?,
                })
            }
            "stops" => {
                let Shape::List(items) = value.shape() else {
                    return None;
                };
                stops = Some(items.iter().map(stop).collect::<Option<Vec<_>>>()?);
            }
            _ => return None,
        }
    }
    gradient.stops = List::new(stops?);
    Some(gradient)
}

fn centre<T: Tree>(tree: &T) -> Option<GradientCentre> {
    let Shape::Object(members) = tree.shape() else {
        return None;
    };
    let mut centre = GradientCentre::default();
    for (name, value) in members {
        match name {
            "x" => centre.x = Some(offset(value)?),
            "y" => centre.y = Some(offset(value)?),
            "xEdge" => centre.x_edge = Some(text(value)?),
            "yEdge" => centre.y_edge = Some(text(value)?),
            _ => return None,
        }
    }
    Some(centre)
}

fn stop<T: Tree>(tree: &T) -> Option<GradientStop> {
    match tree.shape() {
        Shape::Str(_) => Some(GradientStop {
            color: color(tree)?,
            offset: None,
            bare: true,
        }),
        Shape::Object(members) => {
            let mut stop = GradientStop {
                color: StyleValue::Null,
                offset: None,
                bare: false,
            };
            for (name, value) in members {
                match name {
                    "color" => stop.color = color(value)?,
                    "offset" => stop.offset = Some(offset(value)?),
                    _ => return None,
                }
            }
            (stop.color != StyleValue::Null).then_some(stop)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
