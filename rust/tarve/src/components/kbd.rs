//! `<Kbd>` (packages/core/src/form-controls.ts): a key as a small bordered, muted box holding its
//! name in 11px semibold text.
use super::Text;
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::{ElementProps, tag};
use crate::props::{Children, create};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use crate::view::View;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides};

/// What a Kbd's builder holds beside its element.
#[derive(Default)]
pub struct KbdState {
    children: Option<Children>,
}

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    let padding = Sides { left: Some(6.into()), right: Some(6.into()), top: Some(2.into()), bottom: Some(2.into()) };
    Style::new()
        .with(StyleKey::MinHeight, 22)
        .with(StyleKey::Padding, StyleValue::Sides(Shared::new(padding)))
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Radius, 4)
        .with(StyleKey::Background, ThemeColor::Muted)
        .with(StyleKey::Shrink, 0)
});

tag!(KbdTag, "Kbd", Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Kbd", "view") }, [OWN], state = KbdState);

pub type KbdProps = ElementProps<KbdTag>;

props! {
    impl ElementProps<KbdTag> => OWN {
        /// The key's name.
        pub fn children<V: View>(mut self, children: impl FnOnce() -> V + 'static) -> Self {
            self.state.children = Some(Children::new(children));
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Kbd(props: KbdProps) -> Node {
    props.render(|root, state| {
        let content = state.children.map(Children::build);
        root.children(create(Text, move |p| p.size(11).weight(600).children(move || content)));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn holds_its_key_in_small_text() {
        let mut view = Headless::new(|| view! { <Kbd>"Ctrl"</Kbd> }, None);
        let document = view.document();
        let text = &document["root"]["children"][0]["children"][0];
        assert_eq!(text["text"], "Ctrl");
        assert_eq!(text["style"]["fontSize"], 11);
    }
}
