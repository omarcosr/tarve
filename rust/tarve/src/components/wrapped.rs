//! A view prop in a wrapper only while it shows anything: TSX's `footer ? <Row>{footer}</Row> :
//! null` (Card's and Modal's footer, Message's actions), `actions ? <Row>{actions}{controls}</Row>
//! : controls` (TitleBar's). The prop may be a region (a closure, `<Show>`, `<For>`) that shows
//! nothing for a while: the wrapper goes with it and comes back.
use crate::dom::{self, Node};
use crate::props::Prop;
use crate::reactive::untrack;
use std::rc::Rc;

/// `content` in what `wrap` makes, there only while it shows anything: built once, kept detached
/// while it shows nothing. A fixed `content` is wrapped or not once (no effect, no signal).
pub(crate) fn wrapped(content: Node, wrap: impl FnOnce(Node) -> Node) -> Node {
    match dom::shows(&content) {
        Prop::Static(false) => Node::empty(),
        Prop::Static(true) => wrap(content),
        Prop::Dynamic(shows) => {
            let wrapper = wrap(content);
            super::tabs::shown(move || if shows() { wrapper.keys().to_vec() } else { Vec::new() })
        }
    }
}

/// What `wrap` makes of `content` and what `rest` builds while `shows` (whether `content` shows
/// anything, `dom::shows`), else what `rest` builds alone. The wrapper is built once, kept
/// detached while hidden; `rest` is built again where it goes (a node is never moved to another
/// parent).
pub(crate) fn wrapped_or(shows: Prop<bool>, content: Node, rest: impl Fn() -> Node + 'static, wrap: impl FnOnce(Node, Node) -> Node) -> Node {
    match shows {
        Prop::Static(true) => wrap(content, rest()),
        Prop::Static(false) => rest(),
        Prop::Dynamic(shows) => {
            let rest = Rc::new(rest);
            let inner = {
                let (shows, rest) = (shows.clone(), rest.clone());
                crate::view::dynamic(move || shows().then(|| untrack(&*rest)))
            };
            let bare = {
                let (shows, rest) = (shows.clone(), rest);
                crate::view::dynamic(move || (!shows()).then(|| untrack(&*rest)))
            };
            let wrapper = wrap(content, inner);
            super::tabs::shown(move || if shows() { wrapper.keys().to_vec() } else { bare.keys().to_vec() })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::checkbox::tests::{find, follows, plain};
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::Value;

    /// The composites with a wrapped view prop.
    #[derive(Clone, Copy, Debug)]
    enum Of {
        Card,
        Message,
        Modal,
        Sheet,
    }

    const ALL: [Of; 4] = [Of::Card, Of::Message, Of::Modal, Of::Sheet];

    /// `of` with `footer` as its footer (Message: its actions), or with it left out.
    fn composite(of: Of, footer: Option<Node>) -> Node {
        match (of, footer) {
            (Of::Card, Some(footer)) => view! { <Card title="T" footer={footer} /> }.into_node(),
            (Of::Card, None) => view! { <Card title="T" /> }.into_node(),
            (Of::Message, Some(actions)) => view! { <Message actions={actions}>"Hi"</Message> }.into_node(),
            (Of::Message, None) => view! { <Message>"Hi"</Message> }.into_node(),
            (Of::Modal, Some(footer)) => view! { <Modal open title="T" footer={footer}><Text>"body"</Text></Modal> }.into_node(),
            (Of::Modal, None) => view! { <Modal open title="T"><Text>"body"</Text></Modal> }.into_node(),
            (Of::Sheet, Some(footer)) => view! { <Sheet open title="T" footer={footer}><Text>"body"</Text></Sheet> }.into_node(),
            (Of::Sheet, None) => view! { <Sheet open title="T"><Text>"body"</Text></Sheet> }.into_node(),
        }
    }

    fn foot() -> Node {
        view! { <Text id="foot">"foot"</Text> }.into_node()
    }

    fn document(of: Of, footer: impl FnOnce() -> Option<Node> + 'static) -> Value {
        plain(Headless::new(move || composite(of, footer()), None).document()["root"].take())
    }

    fn count(node: &Value) -> usize {
        1 + node["children"].as_array().map_or(0, |children| children.iter().map(count).sum())
    }

    #[test]
    fn a_fixed_footer_is_wrapped_and_one_left_out_is_not() {
        for of in ALL {
            let (shown, left_out) = (document(of, || Some(foot())), document(of, || None));
            assert!(find(&shown, "foot").is_some(), "{of:?}");
            assert_eq!(count(&shown), count(&left_out) + 2, "{of:?}: the footer in its row");
            assert_eq!(document(of, || Some(Node::empty())), left_out, "{of:?}: a footer showing nothing is none");
        }
    }

    #[test]
    fn a_closure_giving_nothing_then_something_brings_its_wrapper() {
        for of in ALL {
            for (a, b) in [(false, true), (true, false)] {
                follows(a, b, move |shown: Prop<bool>| match shown {
                    Prop::Static(shown) => composite(of, shown.then(foot)),
                    Prop::Dynamic(read) => composite(of, Some((move || read().then(foot)).into_node())),
                });
                // Keyed: the element its last run built is kept.
                follows(a, b, move |shown: Prop<bool>| match shown {
                    Prop::Static(shown) => composite(of, shown.then(foot)),
                    Prop::Dynamic(read) => composite(of, Some((move || read().then(|| view! { <Text key="foot" id="foot">"foot"</Text> })).into_node())),
                });
            }
        }
    }

    #[test]
    fn a_show_footer_brings_its_wrapper_as_it_shows() {
        for of in ALL {
            for (a, b) in [(false, true), (true, false)] {
                follows(a, b, move |shown: Prop<bool>| match shown {
                    Prop::Static(shown) => composite(of, shown.then(foot)),
                    Prop::Dynamic(read) => composite(of, Some(view! { <Show when={move || read()}><Text id="foot">"foot"</Text></Show> }.into_node())),
                });
            }
        }
    }

    #[test]
    fn a_for_footer_shows_while_it_has_items() {
        for of in ALL {
            for (a, b) in [(Vec::new(), vec![1, 2]), (vec![1, 2], Vec::new())] {
                follows(a, b, move |items: Prop<Vec<i32>>| match items {
                    Prop::Static(items) => composite(of, (!items.is_empty()).then(|| items.iter().map(|item| view! { <Text>{*item}</Text> }.into_node()).collect::<Vec<_>>().into_node())),
                    Prop::Dynamic(read) => {
                        composite(of, Some(view! { <For each={move || read()} key={|item: &i32| *item}>{|item: i32| view! { <Text>{item}</Text> }}</For> }.into_node()))
                    }
                });
            }
        }
    }

    #[test]
    fn an_animate_presence_footer_shows_while_present() {
        for of in ALL {
            for (a, b) in [(false, true), (true, false)] {
                follows(a, b, move |present: Prop<bool>| match present {
                    Prop::Static(present) => composite(of, present.then(|| view! { <View id="foot" style={{ opacity: 0 }} /> }.into_node())),
                    Prop::Dynamic(read) => composite(
                        of,
                        Some(view! { <AnimatePresence present={move || read()} exit={{ opacity: 0 }}><View id="foot" style={{ opacity: 0 }} /></AnimatePresence> }.into_node()),
                    ),
                });
            }
        }
    }
}
