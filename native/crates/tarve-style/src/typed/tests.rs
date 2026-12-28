use super::*;
use crate::{HostKey, Rgba, theme::ThemeColor};

fn object(fields: impl IntoIterator<Item = (&'static str, StyleValue)>) -> StyleValue {
    StyleValue::object(fields)
}

fn list(items: impl IntoIterator<Item = StyleValue>) -> StyleValue {
    StyleValue::List(items.into_iter().collect())
}

#[test]
fn literals_take_their_key_typed_form() {
    let padding = object([
        ("top", 20.into()),
        ("left", "auto".into()),
        ("right", "10%".into()),
    ]);
    let sides = Sides {
        top: Some(StyleValue::Number(20.0)),
        left: Some(StyleValue::Auto),
        right: Some(StyleValue::Length(10.0, crate::Unit::Percent)),
        ..Sides::default()
    };
    assert_eq!(
        padding.typed(StyleKey::Padding),
        StyleValue::Sides(Shared::new(sides))
    );

    let radius = object([("topLeft", 9.into())]);
    let corners = Corners {
        top_left: Some(StyleValue::Number(9.0)),
        ..Corners::default()
    };
    assert_eq!(
        radius.typed(StyleKey::Radius),
        StyleValue::Corners(Shared::new(corners))
    );

    let shadow = object([
        ("x", 1.into()),
        ("y", 2.into()),
        ("color", "primary".into()),
        ("inset", true.into()),
    ]);
    let StyleValue::Shadows(shadows) = list([shadow.clone(), shadow]).typed(StyleKey::BoxShadow)
    else {
        panic!()
    };
    assert_eq!(shadows.len(), 2);
    assert_eq!(shadows[0].color, StyleValue::from(ThemeColor::Primary));
    assert_eq!(shadows[0].inset, Some(true));

    let StyleValue::Transform(transform) =
        object([("rotate", 45.into()), ("scaleX", 1.5.into())]).typed(StyleKey::Transform)
    else {
        panic!()
    };
    assert_eq!(
        (transform.rotate, transform.scale_x),
        (Some(45.0), Some(1.5))
    );

    let gradient = object([
        ("type", "linear".into()),
        ("angle", 90.into()),
        (
            "stops",
            list([
                "#FFF".into(),
                object([("color", "#0000ff".into()), ("offset", "10px".into())]),
            ]),
        ),
    ]);
    let StyleValue::Gradient(typed) = gradient.typed(StyleKey::Background) else {
        panic!()
    };
    assert_eq!(
        (typed.kind, typed.angle, typed.stops.len()),
        (GradientKind::Linear, Some(90.0), 2)
    );
    assert_eq!(
        typed.stops[0].color,
        StyleValue::Color(Rgba {
            r: 255,
            g: 255,
            b: 255,
            a: 255
        })
    );
    let StyleValue::List(layers) =
        list([gradient, "#ff0000".into()]).typed(StyleKey::BackgroundLayers)
    else {
        panic!()
    };
    assert!(matches!(layers[0], StyleValue::Gradient(_)));
    assert_eq!(
        layers[1],
        StyleValue::Color(Rgba {
            r: 255,
            g: 0,
            b: 0,
            a: 255
        })
    );
}

#[test]
fn what_has_no_typed_form_keeps_its_shape() {
    let transition = object([(
        "opacity",
        object([("duration", 200.into()), ("easing", "easeOut".into())]),
    )]);
    assert_eq!(transition.typed(StyleKey::Transition), transition);
    let odd = object([("top", 1.into()), ("middle", 2.into())]);
    assert_eq!(odd.typed(StyleKey::Padding), odd);
    let colors = object([("top", "#ff0000".into())]);
    assert_eq!(
        colors.typed(StyleKey::BorderColors),
        object([(
            "top",
            StyleValue::Color(Rgba {
                r: 255,
                g: 0,
                b: 0,
                a: 255
            })
        )])
    );
    assert_eq!(
        StyleValue::from("50%").typed(StyleKey::Width),
        StyleValue::Length(50.0, crate::Unit::Percent)
    );
    assert_eq!(
        StyleValue::from("auto").typed(HostKey::OverflowX),
        StyleValue::from("auto")
    );
    let nested = object([("opacity", 0.5.into())]);
    assert_eq!(nested.typed(StyleKey::Hover), nested);
}

/// The JSON reader and `StyleValue::typed` give one value for one literal (strings here type the
/// same with both coercions).
#[cfg(feature = "json")]
#[test]
fn json_and_literals_type_alike() {
    use serde_json::{Value, json};
    fn literal(value: &Value) -> StyleValue {
        match value {
            Value::Null => StyleValue::Null,
            Value::Bool(value) => StyleValue::Bool(*value),
            Value::Number(number) => StyleValue::Number(number.as_f64().unwrap()),
            Value::String(text) => StyleValue::from(text.as_str()),
            Value::Array(items) => list(items.iter().map(literal)),
            Value::Object(map) => StyleValue::Object(
                map.iter()
                    .map(|(name, value)| Field {
                        name: Text::new(name.as_str()),
                        value: literal(value),
                    })
                    .collect(),
            ),
        }
    }
    for (key, value) in [
        (StyleKey::Padding, json!({ "top": 4, "left": "auto" })),
        (
            StyleKey::Radius,
            json!({ "topLeft": 2, "bottomRight": "50%" }),
        ),
        (
            StyleKey::BoxShadow,
            json!([{ "x": 0, "y": 4, "color": "var(--ring)" }, { "x": 1, "color": "#ffffff" }]),
        ),
        (
            StyleKey::BoxShadow,
            json!({ "x": "1px", "color": "#000000" }),
        ),
        (
            StyleKey::Transform,
            json!({ "xPercent": -50, "rotate": 45 }),
        ),
        (
            StyleKey::Background,
            json!({ "type": "radial", "at": { "x": 0.5, "y": "10px", "xEdge": "right" }, "size": ["10px", "20%"], "stops": ["red", { "color": "#0000ff", "offset": 0.5 }] }),
        ),
        (
            StyleKey::BackgroundLayers,
            json!(["#ff0000", { "type": "linear", "stops": ["red"] }]),
        ),
        (
            StyleKey::Transition,
            json!({ "opacity": { "duration": 200, "easing": "easeOut" } }),
        ),
        (StyleKey::Filter, json!([{ "grayscale": 1 }, { "blur": 2 }])),
    ] {
        assert_eq!(
            literal(&value).typed(key),
            StyleValue::from_json(key, &value).unwrap(),
            "{key:?}: {value}"
        );
    }
}
