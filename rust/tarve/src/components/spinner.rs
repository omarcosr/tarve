//! `<Spinner size label>` (packages/core/src/extra-controls.ts): a loading indicator, an arc native
//! turns once every 800 ms (`style.spin`). Native drives the turn, so the app does no work for it,
//! and a spinner that is not drawn turns nothing.
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::{Content, Kind};
use crate::dom::{D_STYLE, Dom, El, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use tarve_native::host::{Node as NativeNode, SvgSource};
use tarve_style::theme::ThemeColor;

/// What a Spinner's builder holds beside its element.
#[derive(Default)]
pub struct SpinnerState {
    label: Option<Prop<String>>,
}

/// svg.ts `serializeSvg` of the spinner's `Svg` (stroke 2.5): a faint ring and the arc.
const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" color="#000000" data-tarve-current-color="1" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9" opacity="0.2"/><path d="M12 3a9 9 0 0 1 9 9"/></svg>"##;

static SIZE: AttrDef = AttrDef { name: "size", apply: |_, _| {} };

/// The Svg's box (`size` square, kept from shrinking, inked in the foreground) and the turn.
fn look(el: &El) -> Style {
    let size = el.attr(SIZE.name).and_then(AttrValue::as_number).unwrap_or(18.0);
    Style::new()
        .with(StyleKey::Width, size)
        .with(StyleKey::Height, size)
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Foreground, ThemeColor::Foreground)
        .with(StyleKey::Spin, 800)
}

fn finish(_: &Dom, _: &El, node: &mut NativeNode, _: &mut Style) {
    node.extra_mut().svg = SvgSource::new(SVG);
}

tag!(
    SpinnerTag,
    "Spinner",
    Kind { content: Content::Leaf, defaults: Some(look), finish: Some(finish), ..Kind::block("Spinner", "svg") },
    [OWN],
    state = SpinnerState
);

pub type SpinnerProps = ElementProps<SpinnerTag>;

props! {
    impl ElementProps<SpinnerTag> => OWN {
        /// Its width and height (18).
        pub fn size(self, size: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&SIZE, size.into_prop(), D_STYLE);
            self
        }

        /// What assistive technology announces ("Loading").
        pub fn label(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }

        /// It draws only its arc: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Spinner(props: SpinnerProps) -> Node {
    props.render(|root, state| {
        let label = Prop::given_or(state.label, "Loading".to_string());
        root.attr(&CONTROL, label.map(|label| AttrValue::shared(ControlProps::new("progress").label(label))));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn it_turns_natively_and_names_itself() {
        let busy = signal(String::from("Busy"));
        let mut view = Headless::new(move || view! { <Spinner size={24} label={busy} /> }, None);
        let document = view.document();
        let spinner = &document["root"]["children"][0];
        assert_eq!(spinner["kind"], "svg");
        assert_eq!(spinner["style"]["spin"], 800);
        assert_eq!(spinner["style"]["width"], 24);
        assert_eq!(spinner["control"]["role"], "progress");
        assert_eq!(spinner["control"]["label"], "Busy");
        busy.set(String::from("Saving"));
        view.advance(std::time::Duration::ZERO);
        assert_eq!(view.document()["root"]["children"][0]["control"]["label"], "Saving");
    }

    #[test]
    fn its_props_follow_signals() {
        use crate::components::sheet::assert_follows;
        assert_follows(18.0, 30.0, |size| view! { <Spinner size={size} /> });
        assert_follows(String::from("Loading"), String::from("Busy"), |label| view! { <Spinner label={label} /> });
    }
}
