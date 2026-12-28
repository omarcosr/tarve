//! `<Progress value max label>` (packages/core/src/controls.ts): a track filled to `value / max`, the
//! fill in its style's `foreground` (the theme's primary by default) and rounded as the track. The
//! element is the track: its style but `foreground` is the track's.
use super::View;
use super::checkbox::style_prop;
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::{Dom, El, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::props::{IntoProp, Prop, create};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

/// What a Progress's builder holds beside its element.
#[derive(Default)]
pub struct ProgressState {
    value: Option<Prop<f64>>,
    max: Option<Prop<f64>>,
    label: Option<Prop<String>>,
}

static TRACK: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Width, "100%")
        .with(StyleKey::Height, 8)
        .with(StyleKey::Radius, 4)
        .with(StyleKey::Background, ThemeColor::Secondary)
});

/// Its style's `foreground` colours the fill, not the track.
fn track(_: &Dom, _: &El, mut style: Style) -> Style {
    style.remove(StyleKey::Foreground);
    style
}

tag!(
    ProgressTag,
    "Progress",
    Kind { defaults: Some(|_| TRACK.clone()), prepare: Some(track), ..Kind::block("Progress", "view") },
    [OWN],
    state = ProgressState
);

pub type ProgressProps = ElementProps<ProgressTag>;

props! {
    impl ElementProps<ProgressTag> => OWN {
        pub fn value(mut self, value: impl IntoProp<Prop<f64>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        /// What `value` reaches when full (100 by default).
        pub fn max(mut self, max: impl IntoProp<Prop<f64>>) -> Self {
            self.state.max = Some(max.into_prop());
            self
        }

        /// Its accessible label.
        pub fn label(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }

        /// What it holds is its own: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

/// How full it is, 0 to 1 (0 when either number is not finite or `max` is not above 0).
fn ratio(value: f64, max: f64) -> f64 {
    if value.is_finite() && max.is_finite() && max > 0.0 { (value / max).clamp(0.0, 1.0) } else { 0.0 }
}

#[allow(non_snake_case)]
pub fn Progress(props: ProgressProps) -> Node {
    props.render(|root, state| {
        let ProgressState { value, max, label } = state;
        let value = Prop::given_or(value, 0.0);
        let max = Prop::given_or(max, 100.0);
        let label = Prop::given_or(label, String::new());
        // Its style's `foreground` and `radius`, which the fill takes; before its own reactive
        // attributes, which are not the props it follows.
        let paint = root.watched(|el| {
            let style = el.own_style();
            (style.get(StyleKey::Foreground).cloned(), style.get(StyleKey::Radius).cloned())
        });
        let numbers = value.zip(max);
        let control = numbers.clone().zip(label).map(|((value, max), label)| {
            AttrValue::shared(ControlProps::new("progress").label(label).value(ratio(value, max) * max).min(0.0).max(max))
        });
        root.attr(&CONTROL, control);
        let look = numbers.zip(paint).map(|((value, max), (fill, radius))| {
            Style::new()
                .with(StyleKey::Width, format!("{}%", ratio(value, max) * 100.0))
                .with(StyleKey::Height, "100%")
                .with(StyleKey::Radius, radius.unwrap_or(StyleValue::from(4)))
                .with(StyleKey::Background, fill.unwrap_or(StyleValue::from(ThemeColor::Primary)))
        });
        root.children(create(View, move |p| p.style(style_prop(look))));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use super::super::checkbox::tests::{find, follows, styled};
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn value_max_and_label_follow_their_props() {
        follows(30.0, 60.0, |value: Prop<f64>| view! { <Progress value={value} /> });
        follows(100.0, 50.0, |max: Prop<f64>| view! { <Progress value={30} max={max} /> });
        follows(String::from("A"), String::from("B"), |label: Prop<String>| view! { <Progress value={30} label={label} /> });
        follows(String::from("#123456"), String::from("#654321"), |ink: Prop<String>| view! { <Progress value={30} style={styled(crate::style::StyleKey::Foreground, ink)} /> });
    }

    #[test]
    fn the_fill_follows_the_value_within_the_track() {
        let slot = std::rc::Rc::new(std::cell::Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let value = signal(30.0);
                handle.set(Some(value));
                view! { <Progress id="bar" value={value} max={120} label="Load" style={{ foreground: "#00ff00", radius: 2 }} /> }
            },
            None,
        );
        let bar = |app: &mut Headless| find(&app.document()["root"], "bar").unwrap().clone();
        let first = bar(&mut app);
        assert_eq!(first["control"]["value"], 30.0);
        assert_eq!(first["control"]["max"], 120.0);
        assert!(first["style"].get("foreground").is_none(), "the fill's colour stays off the track");
        assert_eq!(first["children"][0]["style"]["width"], "25%");
        assert_eq!(first["children"][0]["style"]["radius"], 2);
        slot.get().unwrap().set(500.0);
        app.advance(std::time::Duration::ZERO);
        let full = bar(&mut app);
        assert_eq!(full["children"][0]["style"]["width"], "100%");
        assert_eq!(full["control"]["value"], 120.0);
    }
}
