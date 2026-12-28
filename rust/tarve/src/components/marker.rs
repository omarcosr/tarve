//! `<Marker label>` (packages/core/src/chat-controls.ts): a divider across a conversation, a line
//! each side of its label (or of what it holds; text in small muted type).
use super::{Text, View};
use crate::dom::kind::Kind;
use crate::dom::{self, ElKind, Node};
use crate::elements::{ElementProps, tag};
use crate::props::{Children, Prop, create};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

/// What a Marker's builder holds beside its element.
#[derive(Default)]
pub struct MarkerState {
    label: Option<Prop<String>>,
    children: Option<Children>,
}

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new().with(StyleKey::Direction, "row").with(StyleKey::Align, "center").with(StyleKey::Gap, 10).with(StyleKey::Width, "100%")
});

static LINE: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Height, 1).with(StyleKey::Background, ThemeColor::Border));

tag!(MarkerTag, "Marker", Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Marker", "row") }, [OWN], state = MarkerState);

pub type MarkerProps = ElementProps<MarkerTag>;

props! {
    impl ElementProps<MarkerTag> => OWN {
        /// Its text, when it holds nothing.
        pub fn label(mut self, label: impl crate::props::IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }

        /// What it shows between its lines, in place of `label`.
        pub fn children<V: crate::view::View>(mut self, children: impl FnOnce() -> V + 'static) -> Self {
            self.state.children = Some(Children::new(children));
            self
        }
    }
}

fn small(text: Node) -> Node {
    create(Text, move |p| p.size(11).color("var(--muted-foreground)").children(move || text))
}

#[allow(non_snake_case)]
pub fn Marker(props: MarkerProps) -> Node {
    props.render(|root, state| {
        let MarkerState { label, children } = state;
        let content = match children {
            Some(children) => {
                let node = children.build();
                // Text alone is set small and muted.
                let text = matches!(node.keys(), [key] if dom::with(|dom| dom.get(*key).is_some_and(|el| matches!(el.kind, ElKind::Text))));
                if text { small(node) } else { node }
            }
            // TSX: `children ?? label`, nothing while the label is left out ("" is a label).
            None => match label {
                Some(label) => {
                    let shown = Prop::given(Some(label.clone())).map(|label| label.is_some());
                    super::checkbox::when(shown, move || small(super::checkbox::prop_text(label.clone())))
                }
                None => Node::empty(),
            },
        };
        let line = || create(View, |p| p.flex(1).style(LINE.clone()));
        root.children((line(), content, line()));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use super::super::checkbox::tests::{find, follows};
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn label_follows_its_prop() {
        follows(String::from("Today"), String::from("Yesterday"), |label: Prop<String>| view! { <Marker label={label} /> });
    }

    #[test]
    fn its_label_or_text_sits_small_between_two_lines() {
        let mut app = Headless::new(
            || view! { <Column><Marker id="today" label="Today" /><Marker id="held">"Yesterday"</Marker><Marker id="empty" /></Column> },
            None,
        );
        let document = app.document();
        let today = find(&document["root"], "today").unwrap();
        assert_eq!(today["children"].as_array().unwrap().len(), 3);
        assert_eq!(today["children"][1]["text"], "Today");
        assert_eq!(today["children"][1]["style"]["fontSize"], 11);
        assert_eq!(find(&document["root"], "held").unwrap()["children"][1]["text"], "Yesterday");
        assert_eq!(find(&document["root"], "empty").unwrap()["children"].as_array().unwrap().len(), 2);
    }
}
