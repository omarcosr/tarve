use super::*;
use crate::{CalcSum, Unit};

fn style(source: &str) -> Style {
    match parse_style(source) {
        Ok(style) => style,
        Err(error) => panic!("{source}: {error}"),
    }
}

fn get(source: &str, key: StyleKey) -> StyleValue {
    style(source).get(key).cloned().unwrap_or(StyleValue::Null)
}

#[test]
fn declarations_split_outside_parentheses_and_quotes() {
    let list = declaration_list(
        "background: url(data:image/png;base64,AAAA); color: red; content: \"a;b\" !important",
    );
    let pairs: Vec<_> = list.iter().map(|d| (d.name.as_str(), d.value)).collect();
    assert_eq!(
        pairs,
        [
            ("background", "url(data:image/png;base64,AAAA)"),
            ("color", "red"),
            ("content", "\"a;b\"")
        ]
    );
    assert_eq!(list[1].offset, 45);
    assert_eq!(list[1].len, "color: red".len());
}

#[test]
fn custom_properties_of_the_list_substitute() {
    let source = "--gap: 12px; --wide: calc(var(--gap) * 2); padding: var(--gap); width: var(--wide); margin: var(--missing, 4px)";
    let parsed = style(source);
    assert_eq!(
        parsed.get(StyleKey::Padding),
        Some(&StyleValue::Number(12.0))
    );
    assert_eq!(parsed.get(StyleKey::Width), Some(&StyleValue::Number(24.0)));
    assert_eq!(parsed.get(StyleKey::Margin), Some(&StyleValue::Number(4.0)));
    assert!(parse_style("padding: var(--missing)").is_err());
}

#[test]
fn lengths_units_and_math() {
    assert_eq!(
        get("width: 10ch; font-size: 20px", StyleKey::Width),
        StyleValue::Number(100.0)
    );
    assert_eq!(
        get("width: 50%", StyleKey::Width),
        StyleValue::Length(50.0, Unit::Percent)
    );
    assert_eq!(
        get("height: 100vh", StyleKey::Height),
        StyleValue::Length(100.0, Unit::Vh)
    );
    assert_eq!(
        get("width: 2.54cm", StyleKey::Width),
        StyleValue::Number(96.0)
    );
    assert_eq!(
        get("width: calc(100% - 2rem)", StyleKey::Width),
        StyleValue::calc(Calc::Sum(CalcSum {
            px: -32.0,
            percent: 100.0,
            ..CalcSum::default()
        }))
    );
    assert_eq!(
        calc_text(
            match &get("max-width: min(100% - 2rem, 600px)", StyleKey::MaxWidth) {
                StyleValue::Calc(calc) => calc,
                other => panic!("{other:?}"),
            }
        ),
        "min(100% - 32px, 600px)"
    );
    assert_eq!(
        get("z-index: calc(infinity)", StyleKey::ZIndex),
        StyleValue::Number(2147483647.0)
    );
    assert_eq!(
        get("font-size: calc(50% + 1rem)", StyleKey::FontSize),
        StyleValue::Number(24.0)
    );
}

#[test]
fn shorthands_expand() {
    let s = style(
        "margin: 4px 6px; padding: 1px 2px 3px; border: 1px solid red; border-radius: 10px / 20px",
    );
    assert!(matches!(
        s.get(StyleKey::Margin),
        Some(StyleValue::Sides(_))
    ));
    assert_eq!(s.get(StyleKey::BorderWidth), Some(&StyleValue::Number(1.0)));
    assert_eq!(s.get(StyleKey::BorderStyle), Some(&StyleValue::Keyword(2)));
    assert_eq!(
        s.get(StyleKey::BorderColor),
        Some(&StyleValue::Color(Rgba::rgb(255, 0, 0)))
    );
    assert_eq!(s.get(StyleKey::Radius), Some(&StyleValue::Number(10.0)));
    assert_eq!(
        get("flex-flow: column wrap", StyleKey::Wrap),
        StyleValue::Bool(true)
    );
    assert_eq!(
        get("grid-area: 1 / 2 / 3 / 4", StyleKey::GridRow),
        StyleValue::str("1 / 3")
    );
}

#[test]
fn transforms_and_transitions() {
    let s = style("translate: 10px 20%; rotate: 45deg; scale: 2");
    let Some(StyleValue::Transform(transform)) = s.get(StyleKey::Transform) else {
        panic!()
    };
    assert_eq!(
        (
            transform.x,
            transform.y_percent,
            transform.rotate,
            transform.scale
        ),
        (Some(10.0), Some(20.0), Some(45.0), Some(2.0))
    );
    let transition = get("transition: translate 0.3s ease-out", StyleKey::Transition);
    let config = transition.field("transform").expect("transform");
    assert_eq!(config.field("duration"), Some(&StyleValue::Number(300.0)));
    assert_eq!(config.field("easing"), Some(&StyleValue::str("easeOut")));
}

#[test]
fn errors_name_the_nearest_property_and_keyword() {
    let error = parse_declarations("color: red; backgrund: blue").unwrap_err();
    assert_eq!(error.offset, 12);
    assert_eq!(error.len, "backgrund: blue".len());
    assert!(
        error.message.contains("did you mean `background`"),
        "{}",
        error.message
    );
    let error = parse_declarations("display: flx").unwrap_err();
    assert!(
        error.message.contains("did you mean `flex`"),
        "{}",
        error.message
    );
    let error = parse_declarations("color: rde").unwrap_err();
    assert!(
        error.message.contains("did you mean `red`"),
        "{}",
        error.message
    );
    let (style, errors) = parse_style_lenient("color: red; width: wide; height: 4px");
    assert_eq!(errors.len(), 1);
    assert_eq!(style.len(), 2);
}

#[test]
fn colours_shadows_and_gradients() {
    assert_eq!(
        get("color: rgb(0 0 0 / 50%)", StyleKey::Foreground),
        StyleValue::Color(Rgba::new(0, 0, 0, 128))
    );
    assert_eq!(
        get("color: var(--primary)", StyleKey::Foreground),
        StyleValue::from(crate::theme::ThemeColor::Primary)
    );
    assert!(matches!(
        get(
            "box-shadow: 0 1px 2px red, inset 0 0 1px #000",
            StyleKey::BoxShadow
        ),
        StyleValue::Shadows(_)
    ));
    assert!(matches!(
        get(
            "background: linear-gradient(red, blue)",
            StyleKey::Background
        ),
        StyleValue::Gradient(_)
    ));
    assert!(matches!(
        get("filter: blur(4px)", StyleKey::Filter),
        StyleValue::Object(_)
    ));
}
