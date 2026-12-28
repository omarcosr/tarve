//! `<Message side author avatarSrc avatarFallback timestamp actions bubbleVariant>`
//! (packages/core/src/chat-controls.ts): a chat message as a full-width row: an avatar (with a
//! picture, a fallback or an author) beside a column of its author and time, a Bubble holding what
//! it is given, and its actions; an `outgoing` one keeps to the end, its avatar after it. Its
//! parts' ids follow its own (`<id>-avatar`, `<id>-bubble`).
use super::checkbox::{prop_text, when};
use super::part_ids::part_ids;
use super::{Avatar, Bubble, Column, Row, Text};
use crate::dom::attr::AttrDef;
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, El, Node};
use crate::elements::{ElementProps, tag};
use crate::props::{Children, IntoProp, Prop, create};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use crate::view::View;
use std::rc::Rc;
use std::sync::LazyLock;

/// What a Message's builder holds beside its element.
#[derive(Default)]
pub struct MessageState {
    side: Option<Prop<String>>,
    author: Option<Prop<String>>,
    avatar_src: Option<Prop<String>>,
    avatar_fallback: Option<Prop<String>>,
    timestamp: Option<Prop<String>>,
    actions: Option<Node>,
    bubble_variant: Option<Prop<String>>,
    children: Option<Children>,
}

static SIDE: AttrDef = AttrDef { name: "side", apply: |_, _| {} };

fn row(outgoing: bool) -> Style {
    Style::new()
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Align, "start")
        .with(StyleKey::Gap, 8)
        .with(StyleKey::Justify, if outgoing { "end" } else { "start" })
        .with(StyleKey::Width, "100%")
}

static INCOMING: LazyLock<Style> = LazyLock::new(|| row(false));
static OUTGOING: LazyLock<Style> = LazyLock::new(|| row(true));

fn look(el: &El) -> Style {
    if el.attr(SIDE.name).is_some_and(|value| value.as_text() == "outgoing") { OUTGOING.clone() } else { INCOMING.clone() }
}

tag!(MessageTag, "Message", Kind { defaults: Some(look), ..Kind::block("Message", "row") }, [OWN], state = MessageState);

pub type MessageProps = ElementProps<MessageTag>;

props! {
    impl ElementProps<MessageTag> => OWN {
        /// Whose message (`incoming`, by default, or `outgoing`).
        ["incoming", "outgoing"]
        pub fn side(mut self, side: impl IntoProp<Prop<String>>) -> Self {
            let side = side.into_prop();
            self.element().attr_marking(&SIDE, side.clone(), D_STYLE);
            self.state.side = Some(side);
            self
        }

        pub fn author(mut self, author: impl IntoProp<Prop<String>>) -> Self {
            self.state.author = Some(author.into_prop());
            self
        }

        /// The avatar's picture.
        pub fn avatarSrc(mut self, src: impl IntoProp<Prop<String>>) -> Self {
            self.state.avatar_src = Some(src.into_prop());
            self
        }

        /// The avatar's text without a picture (the author's first two letters by default).
        pub fn avatarFallback(mut self, fallback: impl IntoProp<Prop<String>>) -> Self {
            self.state.avatar_fallback = Some(fallback.into_prop());
            self
        }

        pub fn timestamp(mut self, timestamp: impl IntoProp<Prop<String>>) -> Self {
            self.state.timestamp = Some(timestamp.into_prop());
            self
        }

        /// A row under the bubble (buttons).
        pub fn actions(mut self, actions: impl View) -> Self {
            self.state.actions = Some(actions.into_node());
            self
        }

        /// The bubble's variant.
        ["default", "secondary", "destructive"]
        pub fn bubbleVariant(mut self, variant: impl IntoProp<Prop<String>>) -> Self {
            self.state.bubble_variant = Some(variant.into_prop());
            self
        }

        /// What its bubble holds.
        pub fn children<V: View>(mut self, children: impl FnOnce() -> V + 'static) -> Self {
            self.state.children = Some(Children::new(children));
            self
        }
    }
}

/// A prop given or not: its text, `""` when not given or left out.
fn text(prop: &Option<Prop<String>>) -> Prop<String> {
    Prop::given_or(prop.clone(), String::new())
}

#[allow(non_snake_case)]
pub fn Message(props: MessageProps) -> Node {
    props.render(|root, state| {
        let MessageState { side, author, avatar_src, avatar_fallback, timestamp, actions, bubble_variant, children } = state;
        let side = Prop::given_or(side, "incoming".to_string());
        let outgoing = side.clone().map(|side| side == "outgoing");
        let justify = outgoing.clone().map(|outgoing| if outgoing { "end" } else { "start" }.to_string());
        let part = part_ids(&root);
        let (src, name, stamp) = (text(&avatar_src), text(&author), text(&timestamp));
        // TSX: `avatarFallback ?? author?.slice(0, 2).toUpperCase() ?? "?"`, a prop left out undefined.
        let fallback = {
            let resolve = |fallback: Option<String>, author: Option<String>| {
                fallback.or_else(|| author.map(|author| author.chars().take(2).collect::<String>().to_uppercase())).unwrap_or_else(|| "?".to_string())
            };
            let present = |prop: &Option<Prop<String>>| prop.as_ref().and_then(Prop::present);
            if [&avatar_fallback, &author].iter().any(|prop| prop.as_ref().is_some_and(Prop::is_dynamic)) {
                let (fallback, author) = (avatar_fallback.clone(), author.clone());
                Prop::Dynamic(Rc::new(move || resolve(present(&fallback), present(&author))))
            } else {
                Prop::Static(resolve(present(&avatar_fallback), present(&author)))
            }
        };
        let shown = src.clone().zip(text(&avatar_fallback)).zip(name.clone()).map(|((src, fallback), author)| !src.is_empty() || !fallback.is_empty() || !author.is_empty());
        let avatar_id = part("avatar");
        // Its side orders its parts: the avatar before the body, or after it when outgoing.
        let avatar = move |after: bool| {
            let (id, src, fallback) = (avatar_id.clone(), src.clone(), fallback.clone());
            let here = shown.clone().zip(outgoing.clone()).map(move |(shown, outgoing)| shown && outgoing == after);
            when(here, move || {
                let (id, src, fallback) = (id.clone(), src.clone(), fallback.clone());
                create(Avatar, move |p| {
                    let p = match id {
                        Some(id) => p.id(id),
                        None => p,
                    };
                    p.src(src).fallback(fallback).size(32)
                })
            })
        };
        let heading = {
            let (name, stamp, justify) = (name.clone(), stamp.clone(), justify.clone());
            let shown = name.clone().zip(stamp.clone()).map(|(author, timestamp)| !author.is_empty() || !timestamp.is_empty());
            when(shown, move || {
                let (name, stamp, justify) = (name.clone(), stamp.clone(), justify.clone());
                create(Row, move |p| {
                    p.gap(6).justify(justify).children(move || {
                        let author = {
                            let name = name.clone();
                            when(name.clone().map(|author| !author.is_empty()), move || {
                                let name = name.clone();
                                create(Text, move |p| p.size(11).weight(600).children(move || prop_text(name)))
                            })
                        };
                        let time = {
                            let stamp = stamp.clone();
                            when(stamp.clone().map(|timestamp| !timestamp.is_empty()), move || {
                                let stamp = stamp.clone();
                                create(Text, move |p| p.size(11).color("var(--muted-foreground)").children(move || prop_text(stamp)))
                            })
                        };
                        (author, time)
                    })
                })
            })
        };
        let bubble_id = part("bubble");
        let variant = Prop::given_or(bubble_variant, "default".to_string());
        let bubble = create(Bubble, move |p| {
            let p = match bubble_id {
                Some(id) => p.id(id),
                None => p,
            };
            p.side(side).variant(variant).maxWidth("100%").children(move || children.map(Children::build))
        });
        let actions = actions.map(|actions| super::wrapped::wrapped(actions, |actions| create(Row, move |p| p.gap(4).justify(justify).children(move || actions))));
        let body = create(Column, move |p| p.gap(4).style(Style::new().with(StyleKey::MaxWidth, "80%")).children(move || (heading, bubble, actions)));
        root.children((avatar(false), body, avatar(true)));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use super::super::checkbox::tests::{find, follows};
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn an_outgoing_message_keeps_to_the_end_its_avatar_after_it() {
        let mut app = Headless::new(
            || view! { <Column><Message id="m1" side="outgoing" author="ann lee" timestamp="9:00">"Hello"</Message><Message id="m2">"Hi"</Message></Column> },
            None,
        );
        let document = app.document();
        let outgoing = find(&document["root"], "m1").unwrap();
        assert_eq!(outgoing["children"][1]["id"], "m1-avatar");
        assert_eq!(find(&document["root"], "m1-avatar-fallback").unwrap()["text"], "AN");
        assert_eq!(find(&document["root"], "m1-bubble").unwrap()["children"][0]["text"], "Hello");
        let incoming = find(&document["root"], "m2").unwrap();
        assert_eq!(incoming["children"].as_array().unwrap().len(), 1, "no avatar without a picture, fallback or author");
    }

    #[test]
    fn its_props_follow_their_signals() {
        follows(String::from("incoming"), String::from("outgoing"), |side: Prop<String>| view! { <Message id="m" author="ann" side={side}>"Hi"</Message> });
        follows(String::from("ann"), String::from("bo"), |author: Prop<String>| view! { <Message id="m" author={author}>"Hi"</Message> });
        follows(String::new(), String::from("cy"), |author: Prop<String>| view! { <Message id="m" author={author}>"Hi"</Message> });
        follows(String::from("AB"), String::from("CD"), |fallback: Prop<String>| view! { <Message id="m" avatarFallback={fallback}>"Hi"</Message> });
        follows(String::from("a.png"), String::from("b.png"), |src: Prop<String>| view! { <Message id="m" avatarSrc={src}>"Hi"</Message> });
        follows(String::from("9:00"), String::new(), |timestamp: Prop<String>| view! { <Message id="m" timestamp={timestamp}>"Hi"</Message> });
        follows(String::from("default"), String::from("destructive"), |variant: Prop<String>| view! { <Message id="m" bubbleVariant={variant}>"Hi"</Message> });
        follows(String::from("m"), String::from("n"), |id: Prop<String>| view! { <Message id={id} timestamp="9:00">"Hi"</Message> });
    }
}
