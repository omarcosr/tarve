//! `<a>` (inline-text.ts, reconciler/intrinsics.ts, components/link.ts): inside a text, a run
//! underlined in the theme's primary colour; outside one, a link (a pressable its text names). Either
//! way a click calls its `onClick`, then opens `href` with the system's handler; disabled, neither.
use super::Html;
use super::html_global::flow_children;
use crate::dom::attr::AttrDef;
use crate::dom::kind::{Content, Kind};
use crate::dom::{Dom, El, Node};
use crate::elements::{ElementProps, tag};
use crate::event::{ON_CLICK, PointerDetails};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use std::sync::LazyLock;
use tarve_native::host::{Control, Node as NativeNode};
use tarve_style::theme::ThemeColor;

static HREF: AttrDef = AttrDef { name: "href", apply: |_, _| {} };

static LINK: LazyLock<Style> =
    LazyLock::new(|| Style::new().with(StyleKey::TextDecoration, "underline").with(StyleKey::Foreground, ThemeColor::Primary));

/// Outside a text it is a link: a pressable.
fn as_link(_: &Dom, _: &El) -> (&'static str, Content) {
    ("pressable", Content::Block)
}

/// A pressable's look under the link's (`style::under`).
fn press_look(_: &Dom, el: &El, style: Style) -> Style {
    crate::style::under(&crate::components::pressable::LOOK, style, &el.own_style())
}

/// A link's accessible role and name: its `ariaLabel`, else its text.
fn link_control(dom: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    let own = el.attr("ariaLabel").map(|label| label.as_text().trim().to_string());
    let label = match &own {
        Some(label) => label.clone(),
        None => {
            let mut text = String::new();
            for &child in &el.children {
                dom.walk(child, &mut |_, el| {
                    if el.is_text() {
                        text.push_str(&el.text);
                    }
                });
            }
            text.trim().to_string()
        }
    };
    // Its `ariaLabel` names the link, not its node's ARIA.
    if own.is_some()
        && el.attr("aria-label").is_none()
        && let Some(aria) = node.extra_mut().aria.as_mut()
    {
        aria.label = None;
    }
    node.extra_mut().control = Some(Box::new(Control { role: "link".into(), label, max: 100.0, step: 1.0, ..Control::default() }));
}

tag!(
    A,
    "a",
    Kind {
        interactive: true,
        defaults: Some(|_| LINK.clone()),
        resolve: Some(as_link),
        prepare: Some(press_look),
        finish: Some(link_control),
        text_label: true,
        phrasing: true,
        ..Kind::text("a")
    },
    [FLOW, HTML, ANCHOR]
);

impl Html for A {}
flow_children!(A);

props! {
    impl ElementProps<A> => ANCHOR {
        /// The URI a click opens with the system's handler for it.
        pub fn href(self, href: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&HREF, href.into_prop());
            self
        }
    }
}

#[cfg(test)]
thread_local! {
    /// What links opened, in place of the system's handler.
    static OPENED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Opens `href` with the system's handler for it.
fn open(href: &str) {
    #[cfg(test)]
    OPENED.with(|opened| opened.borrow_mut().push(href.to_string()));
    #[cfg(not(test))]
    let _ = crate::api::open_external(href);
}

/// A hyperlink: its `onClick`, then `href` opened.
pub fn a(props: ElementProps<A>) -> Node {
    props.render(|el, _| {
        let key = el.key();
        let (href, app) = crate::dom::with(|dom| (dom.get(key).is_some_and(|el| el.attr(HREF.name).is_some()), dom.handler(key, ON_CLICK.name)));
        if href || app.is_some() {
            el.on(ON_CLICK, move |details: PointerDetails| {
                let (disabled, href) = crate::dom::with(|dom| {
                    let el = dom.get(key);
                    (
                        el.and_then(|el| el.attr("disabled")).is_some_and(|value| value.as_bool()),
                        el.and_then(|el| el.attr(HREF.name)).map(|href| href.as_text().into_owned()),
                    )
                });
                if disabled {
                    return;
                }
                if let Some(app) = &app {
                    ON_CLICK.call(app, details);
                }
                if let Some(href) = href.filter(|href| !href.trim().is_empty()) {
                    open(&href);
                }
            });
        }
        el.into_node()
    })
}

#[cfg(test)]
mod tests {
    use super::OPENED;
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;
    use std::cell::Cell;
    use std::rc::Rc;

    fn opened() -> Vec<String> {
        OPENED.with(|opened| std::mem::take(&mut *opened.borrow_mut()))
    }

    #[test]
    fn a_link_is_a_pressable_its_text_names_that_opens_its_href() {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let mut app = Headless::new(move || view! { <a id="l" href="https://example.com" onClick={move |_| seen.set(seen.get() + 1)}>" Docs "</a> }, None);
        let link = app.node("l").unwrap();
        assert_eq!(link.kind_name(), "pressable");
        assert_eq!(link.style.to_json().get("textDecoration"), Some(&json!("underline")));
        assert_eq!(link.extra().control.as_ref().map(|control| (control.role.as_str(), control.label.as_str())), Some(("link", "Docs")));
        opened();
        app.fire(&[0], "onClick", &[]).unwrap();
        assert_eq!(clicks.get(), 1);
        assert_eq!(opened(), ["https://example.com"]);
    }

    #[test]
    fn disabled_it_neither_calls_nor_opens() {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let mut app = Headless::new(move || view! { <a href="https://example.com" disabled onClick={move |_| seen.set(seen.get() + 1)}>"x"</a> }, None);
        opened();
        app.fire(&[0], "onClick", &[]).unwrap();
        assert_eq!(clicks.get(), 0);
        assert!(opened().is_empty());
    }

    #[test]
    fn its_aria_label_names_the_link() {
        let mut app = Headless::new(|| view! { <a id="l" ariaLabel="Home" href="/">"⌂"</a> }, None);
        let link = app.node("l").unwrap();
        assert_eq!(link.extra().control.as_ref().map(|control| control.label.as_str()), Some("Home"));
        assert!(link.extra().aria.as_ref().is_none_or(|aria| aria.label.is_none()));
    }

    #[test]
    fn in_a_text_it_is_an_underlined_run_that_opens_its_href() {
        let mut app = Headless::new(|| view! { <Text>"see "<a href="https://example.com">"this"</a></Text> }, None);
        let text = app.id_at(&[0]).unwrap();
        let runs = serde_json::to_value(&app.node(&text).unwrap().extra().runs).unwrap();
        assert_eq!(runs[0]["style"], json!({ "textDecoration": "underline" }));
        let run = runs[0]["id"].as_str().unwrap().to_string();
        opened();
        app.send(tarve_native::host::Event::Click(tarve_native::host::Click::of(run)), false);
        assert_eq!(opened(), ["https://example.com"]);
    }
    #[test]
    fn its_label_and_href_follow_signals() {
        use crate::elements::html_global::follows;
        follows(String::from("A"), String::from("B"), |label| view! { <a href="/" ariaLabel={move || crate::elements::AttrValue::Text(label.get().into())}>"x"</a> }, || view! { <a href="/" ariaLabel="B">"x"</a> });
        follows(String::from("/a"), String::from("/b"), |href| view! { <Text><a href={move || href.get()}>"x"</a></Text> }, || view! { <Text><a href="/b">"x"</a></Text> });
    }

    #[test]
    fn its_text_names_it_as_its_children_change() {
        crate::elements::html_global::follows(
            vec![1, 2, 3],
            vec![3, 1],
            |items| view! { <a href="/"><For each={move || items.get()} key={|i: &i32| *i}>{|i: i32| view! { <span>{format!("item {i}")}</span> }}</For></a> },
            || view! { <a href="/"><span>"item 3"</span><span>"item 1"</span></a> },
        );
    }
}