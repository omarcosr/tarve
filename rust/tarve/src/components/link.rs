//! `<Link href label>` (packages/core/src/components/link.ts): a Pressable, underlined in the
//! theme's primary colour, that opens `href` with the system's handler for it after its own
//! `onClick` (not while disabled). Text children lay out in a Text of the link's colour and font;
//! its accessible label is `label`, else the text under it (followed as it changes).
use super::Text;
use super::layout::Container;
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::{self, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::event::{ON_CLICK, PointerDetails};
use crate::props::{IntoProp, Prop, create};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    super::pressable::LOOK.clone().with(StyleKey::TextDecoration, "underline").with(StyleKey::Foreground, ThemeColor::Primary)
});

/// What a Link's builder holds beside its element.
#[derive(Default)]
pub struct LinkState {
    href: Option<Prop<String>>,
    label: Option<Prop<String>>,
}

tag!(
    LinkTag,
    "Link",
    Kind { interactive: true, composed: true, defaults: Some(|_| LOOK.clone()), ..Kind::block("Link", "pressable") },
    [SHORTHANDS, CONTAINER, OWN],
    state = LinkState
);

impl Container for LinkTag {}

pub type LinkProps = ElementProps<LinkTag>;

props! {
    impl ElementProps<LinkTag> => OWN {
        /// The absolute URI it opens (not blank).
        pub fn href(mut self, href: impl IntoProp<Prop<String>>) -> Self {
            self.state.href = Some(href.into_prop());
            self
        }

        /// The accessible label, for a link whose text does not say where it goes (an icon).
        pub fn label(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Link(props: LinkProps) -> Node {
    props.render(|root, LinkState { href, label }| {
        let href = href.filter(|href| !href.get().trim().is_empty()).expect("Link requires a non-empty href.");
        let key = root.key();
        // Left out, it is the link's text's (TSX `label?.trim() ?? …`).
        let control = Prop::given(label).map(|label| {
            let control = ControlProps::new("link");
            AttrValue::shared(match label {
                Some(label) => control.label(label.trim().to_string()),
                None => control,
            })
        });
        root.attr(&CONTROL, control);
        let app = dom::with(|dom| dom.handler(key, ON_CLICK.name));
        root.on(ON_CLICK, move |event: PointerDetails| {
            if dom::with(|dom| dom.get(key).and_then(|el| el.attr("disabled")).is_some_and(AttrValue::as_bool)) {
                return;
            }
            if let Some(app) = &app {
                ON_CLICK.call(app, event);
            }
            let _ = crate::api::open_external(&href.get());
        });
        // Text alone lays out in a Text, which takes the link's colour and font from it as they change.
        let plain = dom::with(|dom| dom.get(key).is_some_and(|el| !dom.holds_elements(&el.children)));
        if plain {
            let pieces = dom::with(|dom| dom.get_mut(key).map(|el| std::mem::take(&mut el.children)).unwrap_or_default());
            let text = create(Text, move |p| p.children(move || Node::from_keys(pieces)));
            dom::with(|dom| dom.append(key, &text.into_keys()));
        }
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::{Value, json};
    use std::cell::Cell;
    use std::rc::Rc;

    fn link(app: &mut Headless) -> Value {
        app.document()["root"]["children"][0].clone()
    }

    #[test]
    fn text_lays_out_in_a_text_of_the_link_font_and_labels_it() {
        let mut app = Headless::new(|| view! { <Link href="https://example.com" style={{ fontSize: 18 }}>"Docs"</Link> }, None);
        let link = link(&mut app);
        assert_eq!(link["kind"], json!("pressable"), "{link}");
        assert_eq!(link["style"]["textDecoration"], json!("underline"), "{link}");
        assert_eq!(link["control"]["role"], json!("link"), "{link}");
        assert_eq!(link["control"]["label"], json!("Docs"), "{link}");
        let text = &link["children"][0];
        assert_eq!((text["kind"].clone(), text["text"].clone()), (json!("text"), json!("Docs")), "{link}");
        assert_eq!(text["style"]["fontSize"], json!(18), "{link}");
    }

    #[test]
    fn the_label_follows_its_text() {
        let word = Rc::new(Cell::new(None));
        let handle = word.clone();
        let mut app = Headless::new(
            move || {
                let label = signal("Docs");
                handle.set(Some(label));
                view! { <Link href="https://example.com">{move || label.get()}</Link> }
            },
            None,
        );
        word.get().unwrap().set("Guide");
        app.advance(std::time::Duration::ZERO);
        assert_eq!(link(&mut app)["control"]["label"], json!("Guide"));
    }

    #[test]
    fn a_label_wins_and_elements_stay_as_written() {
        let mut app = Headless::new(
            || view! { <Link href="https://example.com/x" label=" Info "><Row gap={4}><Text>"with icon"</Text></Row></Link> },
            None,
        );
        let link = link(&mut app);
        assert_eq!(link["control"]["label"], json!("Info"), "{link}");
        assert_eq!(link["children"][0]["kind"], json!("row"), "{link}");
    }

    #[test]
    fn a_label_left_out_is_none() {
        use crate::components::checkbox::tests::follows;
        for (a, b) in [(false, true), (true, false)] {
            follows(a, b, |given: Prop<bool>| match given {
                Prop::Static(true) => view! { <Link href="https://example.com" label="Info">"Docs"</Link> }.into_node(),
                Prop::Static(false) => view! { <Link href="https://example.com">"Docs"</Link> }.into_node(),
                Prop::Dynamic(read) => view! { <Link href="https://example.com" label={Prop::maybe(move || read().then(|| "Info".to_string()))}>"Docs"</Link> }.into_node(),
            });
        }
    }

    #[test]
    fn a_disabled_link_neither_calls_on_click_nor_opens() {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let mut app = Headless::new(
            move || {
                let seen = seen.clone();
                view! { <Link href="https://example.com/off" disabled onClick={move |_| seen.set(seen.get() + 1)}>"Off"</Link> }
            },
            None,
        );
        app.fire(&[0], "onClick", &[]).unwrap();
        assert_eq!(clicks.get(), 0);
    }

    #[test]
    #[should_panic(expected = "Link requires a non-empty href.")]
    fn a_blank_href_is_refused() {
        Headless::new(|| view! { <Link href="  ">"x"</Link> }, None);
    }
}
