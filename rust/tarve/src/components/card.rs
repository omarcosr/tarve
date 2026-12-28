//! `<Card title description footer>` (packages/core/src/controls.ts): a bordered column on the card
//! colour holding a header (title, description), what it is given and a footer row at its end. The
//! element is the column: its props are the column's, but its gap is the card's and its padding
//! its style's.
use super::checkbox::prop_text;
use super::{Column, Row, Text};
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::{ElementProps, tag};
use crate::props::{Children, IntoProp, Prop, create};
use crate::reactive::{computed, untrack};
use crate::style::{Style, StyleKey, StyleValue, tokens};
use crate::surface::props;
use crate::view::View;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

/// What a Card's builder holds beside its element.
#[derive(Default)]
pub struct CardState {
    title: Option<Prop<String>>,
    description: Option<Prop<String>>,
    footer: Option<Node>,
    children: Option<Children>,
}

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Direction, "column")
        .with(StyleKey::Gap, 18)
        .with(StyleKey::Background, ThemeColor::Card)
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Radius, tokens::RADIUS_LG)
        .with(StyleKey::Padding, 22)
});

tag!(CardTag, "Card", Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Card", "column") }, [OWN], state = CardState);

pub type CardProps = ElementProps<CardTag>;

props! {
    impl ElementProps<CardTag> => OWN {
        /// Its heading; with none (or `""`), and no description, no header.
        pub fn title(mut self, title: impl IntoProp<Prop<String>>) -> Self {
            self.state.title = Some(title.into_prop());
            self
        }

        /// The muted line under its title.
        pub fn description(mut self, description: impl IntoProp<Prop<String>>) -> Self {
            self.state.description = Some(description.into_prop());
            self
        }

        /// A row at its end, laid out to the end: markup, or a closure (`move || view! { … }`)
        /// built again each time what it reads changes. Nothing given (`None`) gives no row.
        pub fn footer(mut self, footer: impl crate::view::View) -> Self {
            self.state.footer = Some(footer.into_node());
            self
        }

        /// The card keeps its own gap (18) under its style, as in TSX.
        pub fn gap(self, _gap: impl IntoProp<Prop<f64>>) -> Self {
            self
        }

        /// The card's padding is its style's (22 by default), as in TSX.
        pub fn padding(self, _padding: impl IntoProp<Prop<StyleValue>>) -> Self {
            self
        }

        /// CSS `flex`: `1` is `1 1 0`; a string takes any CSS value.
        pub fn flex(self, flex: impl IntoProp<Prop<StyleValue>>) -> Self {
            self.style_key(StyleKey::Flex, flex.into_prop())
        }

        ["baseline", "center", "end", "flex-end", "flex-start", "start", "stretch"]
        pub fn align(self, align: impl IntoProp<Prop<String>>) -> Self {
            self.style_key(StyleKey::Align, align.into_prop())
        }

        ["around", "between", "center", "end", "evenly", "flex-end", "flex-start", "start", "stretch"]
        pub fn justify(self, justify: impl IntoProp<Prop<String>>) -> Self {
            self.style_key(StyleKey::Justify, justify.into_prop())
        }

        pub fn children<V: View>(mut self, children: impl FnOnce() -> V + 'static) -> Self {
            self.state.children = Some(Children::new(children));
            self
        }
    }
}

/// The header: a column of the title and description that are not empty, when one is not.
fn header(title: &Prop<String>, description: &Prop<String>, (titled, described): (bool, bool)) -> Option<Node> {
    let (title, description) = (title.clone(), description.clone());
    (titled || described).then(|| {
        create(Column, move |p| {
            p.gap(4).children(move || {
                (
                    titled.then(|| create(Text, move |p| p.size(17).weight(600).children(move || prop_text(title)))),
                    described.then(|| create(Text, move |p| p.size(13).color("var(--muted-foreground)").children(move || prop_text(description)))),
                )
            })
        })
    })
}

#[allow(non_snake_case)]
pub fn Card(props: CardProps) -> Node {
    props.render(|root, state| {
        let CardState { title, description, footer, children } = state;
        let (title, description) = (Prop::given_or(title, String::new()), Prop::given_or(description, String::new()));
        let shown = {
            let (title, description) = (title.clone(), description.clone());
            move || (!title.get().is_empty(), !description.get().is_empty())
        };
        let header = if title.is_dynamic() || description.is_dynamic() {
            // Built again only when a part comes or goes; the texts follow their props.
            let shown = computed(shown);
            (move || {
                let shown = shown.get();
                untrack(|| header(&title, &description, shown))
            })
            .into_node()
        } else {
            header(&title, &description, shown()).into_node()
        };
        let children = children.map(Children::build);
        let footer = footer.map(|footer| super::wrapped::wrapped(footer, |footer| create(Row, move |p| p.gap(8).justify("end").children(move || footer))));
        root.children((header, children, footer));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use super::super::checkbox::tests::{find, follows};
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn title_description_and_footer_follow_their_props() {
        for (a, b) in [("", "Card"), ("Card", "Other"), ("Card", "")] {
            follows(a.to_string(), b.to_string(), |title: Prop<String>| view! { <Card title={title}><Text>"body"</Text></Card> });
            follows(a.to_string(), b.to_string(), |description: Prop<String>| view! { <Card title="T" description={description} /> });
        }
        follows(2, 3, |footer: Prop<i32>| match footer {
            Prop::Static(footer) => view! { <Card title="T" footer={footer} /> }.into_node(),
            Prop::Dynamic(read) => view! { <Card title="T" footer={move || read()} /> }.into_node(),
        });
    }

    #[test]
    fn header_body_and_footer_in_order_and_its_own_gap() {
        let mut app = Headless::new(
            || view! { <Card id="card" title="Card" description="desc" gap={4} footer={<Text>"foot"</Text>}><Text>"body"</Text></Card> },
            None,
        );
        let document = app.document();
        let card = find(&document["root"], "card").unwrap();
        assert_eq!(card["style"]["gap"], 18);
        let children = card["children"].as_array().unwrap();
        assert_eq!(children.len(), 3);
        assert_eq!(children[0]["children"][0]["text"], "Card");
        assert_eq!(children[0]["children"][1]["text"], "desc");
        assert_eq!(children[1]["text"], "body");
        assert_eq!(children[2]["children"][0]["text"], "foot");
    }
}
