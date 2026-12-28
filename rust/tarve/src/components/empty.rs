//! `<Empty title description icon action>` (packages/core/src/form-controls.ts): a bordered card
//! saying there is nothing here: the icon, the centred title and description, the children and an
//! action, stacked and centred.
use super::Text;
use super::checkbox::prop_text;
use super::field::shown_text;
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::{ElementProps, tag};
use crate::props::{Children, IntoProp, Prop, create};
use crate::style::{Style, StyleKey, tokens};
use crate::surface::props;
use crate::view::View;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

/// What an Empty's builder holds beside its element.
#[derive(Default)]
pub struct EmptyState {
    title: Option<Prop<String>>,
    description: Option<Prop<String>>,
    icon: Option<Node>,
    action: Option<Node>,
    children: Option<Children>,
}

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Direction, "column")
        .with(StyleKey::Gap, 10)
        .with(StyleKey::Align, "center")
        .with(StyleKey::Width, "100%")
        .with(StyleKey::MinHeight, 180)
        .with(StyleKey::Padding, 24)
        .with(StyleKey::Justify, "center")
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Radius, tokens::RADIUS_LG)
        .with(StyleKey::Background, ThemeColor::Card)
});

static CENTRED: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::TextAlign, "center"));

tag!(EmptyTag, "Empty", Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Empty", "column") }, [OWN], state = EmptyState);

pub type EmptyProps = ElementProps<EmptyTag>;

props! {
    impl ElementProps<EmptyTag> => OWN {
        pub fn title(mut self, title: impl IntoProp<Prop<String>>) -> Self {
            self.state.title = Some(title.into_prop());
            self
        }

        pub fn description(mut self, description: impl IntoProp<Prop<String>>) -> Self {
            self.state.description = Some(description.into_prop());
            self
        }

        pub fn icon(mut self, icon: impl View) -> Self {
            self.state.icon = Some(icon.into_node());
            self
        }

        /// Last, under the children (a button that adds one).
        pub fn action(mut self, action: impl View) -> Self {
            self.state.action = Some(action.into_node());
            self
        }

        pub fn children<V: View>(mut self, children: impl FnOnce() -> V + 'static) -> Self {
            self.state.children = Some(Children::new(children));
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Empty(props: EmptyProps) -> Node {
    props.render(|root, state| {
        let EmptyState { title, description, icon, action, children } = state;
        let title = Prop::given_or(title, String::new());
        let title = create(Text, move |p| p.size(16).weight(600).style(CENTRED.clone()).children(move || prop_text(title)));
        let description = shown_text(description, |text| {
            create(Text, move |p| p.size(13).color("var(--muted-foreground)").style(CENTRED.clone()).children(move || prop_text(text)))
        });
        root.children((icon, title, description, children.map(Children::build), action));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn stacks_icon_title_description_and_action() {
        let mut view =
            Headless::new(|| view! { <Empty title="Nothing" description="Add one" action={<Button>"Add"</Button>} icon={<Icon name="folder" />} /> }, None);
        let document = view.document();
        let kinds: Vec<_> = document["root"]["children"][0]["children"].as_array().unwrap().iter().map(|child| child["kind"].clone()).collect();
        assert_eq!(kinds, ["svg", "text", "text", "button"]);
    }
}
