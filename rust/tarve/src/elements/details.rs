//! `<details>` and `<summary>` (html-elements.ts `expandHtml`): a column whose first `<summary>` is
//! a button, a chevron before its text, that shows and hides the rest. Open is the `open` prop when
//! given (`onToggle` asks to change it), else kept by the element, closed at first. Overflow that
//! scrolls makes it the scroll area around it (`scroll_area`).
//! Differs from TSX: what it holds beside its summary is built once, where it is written (an element's children), and kept while closed; TSX mounts it afresh each time it opens.
use super::Html;
use super::html_global::{block_node, flow_children};
use super::scroll_area::{block_style, box_finish, scroll_box};
use crate::components::{Icon, TextTag};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::{Content, Kind};
use crate::dom::{D_PROPS, D_STYLE, Dom, El, ElKind, Element, Key, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, Tag, tag};
use crate::event::{ON_CLICK, PointerDetails};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{effect, untrack};
use crate::state::{Controllable, direction};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use std::sync::LazyLock;
use tarve_native::host::Node as NativeNode;

static COLUMN: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Direction, "column"));
static SUMMARY: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Radius, 0)
        .with(StyleKey::UserSelect, "none")
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Gap, 6)
        .with(StyleKey::Align, "center")
});

/// The summary is its details element's button.
static IN_DETAILS: AttrDef = AttrDef { name: "inDetails", apply: |_, _| {} };

fn block_finish(_: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    block_node(el, node);
}

/// A named details element's button is `{id}-summary`, after the element it is in: its content's
/// id while it scrolls.
fn name_summary(dom: &mut Dom, key: Key) {
    let Some(el) = dom.get(key) else {
        return;
    };
    let Some(id) = el.app_id().cloned() else {
        return;
    };
    let summary = el.children.iter().copied().find(|child| dom.get(*child).is_some_and(|child| child.attr(IN_DETAILS.name).is_some()));
    let Some(summary) = summary else {
        return;
    };
    if dom.get(summary).and_then(|summary| summary.app_id().map(|id| &**id)).and_then(|named| named.strip_suffix("-summary")) != Some(&*id) {
        dom.rename(summary, Some(&format!("{id}-summary")));
    }
}

/// In a details element a summary is a pressable; elsewhere a text.
fn summary_kind(_: &Dom, el: &El) -> (&'static str, Content) {
    if el.attr(IN_DETAILS.name).is_some() { ("pressable", Content::Block) } else { ("text", Content::Text) }
}

/// A summary shows none of its own style: as a button, the button's look (and focus ring).
fn summary_look(_: &Dom, el: &El, style: Style) -> Style {
    if el.attr(IN_DETAILS.name).is_none() {
        return Style::new();
    }
    match style.get(StyleKey::FocusVisible) {
        Some(ring) => SUMMARY.clone().with(StyleKey::FocusVisible, ring.clone()),
        None => SUMMARY.clone(),
    }
}

/// A summary keeps its id, ARIA and `inert`; as a button, its role and state too, named by the
/// text it holds now ("Details" while it holds none).
fn summary_finish(dom: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    block_node(el, node);
    if let Some(control) = el.attr(CONTROL.name).and_then(|control| control.get::<ControlProps>()) {
        let label: String = el.children.iter().map(|child| text_of(dom, *child)).collect();
        let control = ControlProps { label: if label.is_empty() { "Details".into() } else { label.into() }, ..control.clone() };
        (CONTROL.apply)(&AttrValue::shared(control), node);
    }
}

/// What a details element holds beside its element.
#[doc(hidden)]
#[derive(Default)]
pub struct DetailsState {
    open: Option<Prop<bool>>,
    on_toggle: Option<Callback<bool>>,
}

static DETAILS_BOX: Kind = scroll_box("details", None, box_finish);

tag!(
    Details,
    "details",
    Kind {
        defaults: Some(|_| COLUMN.clone()),
        overflow: Some(block_style),
        scroll_box: Some(&DETAILS_BOX),
        finish: Some(block_finish),
        arrange: Some(name_summary),
        ..Kind::block("details", "view")
    },
    [FLOW, HTML, DETAILS],
    state = DetailsState
);
tag!(
    Summary,
    "summary",
    Kind {
        interactive: true,
        resolve: Some(summary_kind),
        prepare: Some(summary_look),
        finish: Some(summary_finish),
        text_label: true,
        ..Kind::text("summary")
    },
    [FLOW, HTML]
);

impl Html for Details {}
impl Html for Summary {}
flow_children!(Details, Summary);

props! {
    impl ElementProps<Details> => DETAILS {
        /// Whether its content shows; uncontrolled when not given (closed at first).
        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
            self
        }

        /// Its summary was activated: whether it asks to be open.
        pub fn onToggle(mut self, on_toggle: impl IntoProp<Callback<bool>>) -> Self {
            self.state.on_toggle = Some(on_toggle.into_prop());
            self
        }
    }
}

/// The text under `key`, in order.
fn text_of(dom: &Dom, key: Key) -> String {
    let mut text = String::new();
    dom.walk(key, &mut |_, el| {
        if el.is_text() {
            text.push_str(&el.text);
        }
    });
    text
}

/// A disclosure: its summary toggles the rest of what it holds.
pub fn details(props: ElementProps<Details>) -> Node {
    props.render(|root, state| {
        let key = root.key();
        let (id, summary, rest) = crate::dom::with(|dom| {
            let el = dom.get(key);
            let children = el.map(|el| el.children.clone()).unwrap_or_default();
            let summary = children.iter().copied().find(|child| dom.get(*child).and_then(El::element_kind).is_some_and(|kind| kind.name == "summary"));
            let rest: Vec<Key> = children.iter().copied().filter(|child| Some(*child) != summary).collect();
            (el.and_then(|el| el.app_id().map(|id| &**id).map(str::to_string)), summary, rest)
        });
        // Its chevron points to the inline end: its own direction, as it is now and later, else the one it is in.
        let own_direction = crate::dom::watched(key, El::text_direction);
        let inherited = direction(None);
        let open = Controllable::new(state.open, false, state.on_toggle);
        // Its button is an element of its own: the summary written keeps the props it was given (and
        // its id, which TSX's button does not take) and hands the button its ARIA, `inert` and
        // handlers (and what reactive ones write later), never its style or classes.
        let written = summary;
        let summary = Element::new(<Summary as Tag>::kind()).into_node().into_keys()[0];
        let parts = crate::dom::with(|dom| {
            let parts = written.and_then(|written| dom.get(written)).map(|el| el.children.clone()).unwrap_or_default();
            let texts: Vec<bool> = parts.iter().map(|part| dom.get(*part).is_some_and(|el| matches!(el.kind, ElKind::Text))).collect();
            if let Some(written) = written {
                dom.replace_children(written, Vec::new());
            }
            parts.into_iter().zip(texts).collect::<Vec<_>>()
        });
        let chevron = open.clone();
        let icon = create(Icon, move |p| {
            p.name(move || {
                if chevron.get() {
                    "chevron-down".to_string()
                } else if own_direction.get().map_or(inherited, |own| direction(Some(&own))).is_rtl() {
                    "chevron-left".to_string()
                } else {
                    "chevron-right".to_string()
                }
            })
            .size(12.0)
        });
        let mut content = icon.into_keys();
        if parts.is_empty() {
            let text = Element::new(<TextTag as Tag>::kind());
            text.children("Details");
            content.extend(text.into_node().into_keys());
        }
        for (part, text) in parts {
            if text {
                let wrap = Element::new(<TextTag as Tag>::kind());
                wrap.children(Node::from_keys(vec![part]));
                content.extend(wrap.into_node().into_keys());
            } else {
                content.push(part);
            }
        }
        let toggle = open.clone();
        let click = ON_CLICK.handler(move |_: PointerDetails| toggle.set(!toggle.get_untracked()));
        let dropped = crate::dom::with(|dom| {
            dom.append(summary, &content);
            dom.set_attr(summary, &IN_DETAILS, true.into(), D_STYLE);
            let mut dropped = Vec::new();
            if let Some(written) = written {
                dropped = dom.hand_over(written, summary, |_| true);
                if let Some(el) = dom.get_mut(written) {
                    el.kind = ElKind::Fragment(None);
                }
                dom.append(summary, &[written]);
            }
            if let Some(id) = &id {
                dom.set_app_id(summary, &format!("{id}-summary"));
            }
            dom.replace_children(key, Vec::new());
            // Its own click handler goes: it toggles.
            dropped.extend(dom.set_handler(summary, ON_CLICK.name, click));
            dropped
        });
        drop(dropped);
        // Its button's id follows a reactive id of its own.
        if let Prop::Dynamic(read) = crate::dom::watched(key, |el| el.app_id().map(|id| &**id).map(str::to_string)) {
            effect(move || {
                let id = read().map(|id| format!("{id}-summary"));
                crate::dom::with(|dom| dom.rename(summary, id.as_deref()));
            });
        }
        let expanded = open.clone();
        effect(move || {
            // Its label is the text it holds as it compiles (`summary_finish`).
            let control = ControlProps { expanded: Some(expanded.get()), ..ControlProps::new("button") };
            crate::dom::with(|dom| dom.set_attr(summary, &CONTROL, AttrValue::shared(control), D_PROPS));
        });
        // Built once; shown while open.
        let rest = Node::from_keys(rest);
        let anchor = Element::fragment(None);
        let anchor_key = anchor.key();
        let region = effect(move || {
            let shown = open.get();
            untrack(|| {
                let keys = if shown { rest.keys().to_vec() } else { Vec::new() };
                crate::dom::with(|dom| dom.replace_children(anchor_key, keys));
            });
        });
        crate::dom::with(|dom| {
            if let Some(el) = dom.get_mut(anchor_key) {
                el.set_owner(Some(region.id()));
            }
        });
        root.children((Node::from_keys(vec![summary]), anchor.into_node()));
        root.into_node()
    })
}

/// A details element's summary: the button that shows and hides the rest.
pub fn summary(props: ElementProps<Summary>) -> Node {
    props.into_node()
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn its_summary_toggles_the_rest() {
        let told = Rc::new(RefCell::new(Vec::new()));
        let seen = told.clone();
        let mut app = Headless::new(
            move || view! { <details id="more" onToggle={move |open| seen.borrow_mut().push(open)}><summary>"More"</summary><Text>"body"</Text></details> },
            None,
        );
        let button = app.node("more-summary").unwrap();
        assert_eq!(button.extra().control.as_ref().map(|control| (control.label.as_str(), control.expanded)), Some(("More", Some(false))));
        assert_eq!(app.node("more").unwrap().children.len(), 1, "closed: only the summary");
        app.fire(&[0, 0], "onClick", &[]).unwrap();
        let details = app.node("more").unwrap();
        assert_eq!(details.children.len(), 2);
        assert_eq!(details.children[1].text, "body");
        assert_eq!(app.node("more-summary").unwrap().extra().control.as_ref().and_then(|control| control.expanded), Some(true));
        app.fire(&[0, 0], "onClick", &[]).unwrap();
        assert_eq!(app.node("more").unwrap().children.len(), 1);
        assert_eq!(*told.borrow(), [true, false]);
    }

    /// TSX mounts what it holds beside its summary afresh each time it opens.
    #[test]
    #[ignore = "kept, by decision: <details> receives what it holds already built (view!'s child!), so a closure child cannot be told from markup by its type; see the module's Differs line"]
    fn what_it_holds_starts_afresh_each_time_it_opens() {
        use crate::components::modal::tests::{counted, starts_afresh};
        starts_afresh(|open, counts| view! { <details open={move || open.get()}><summary>"S"</summary>{counted(counts.clone())}</details> });
    }

    #[test]
    fn controlled_it_follows_open() {
        let mut app = Headless::new(
            || {
                let open = signal(false);
                view! { <details id="ctl" open={move || open.get()} onToggle={move |next| open.set(next)}><summary>"S"</summary>"body"</details> }
            },
            None,
        );
        app.fire(&[0, 0], "onClick", &[]).unwrap();
        assert_eq!(app.node("ctl").unwrap().children.len(), 2);
    }

    #[test]
    fn without_a_summary_it_reads_details_and_its_chevron_follows_the_direction() {
        let mut app = Headless::new(|| view! { <details id="d" style={{ textDirection: "rtl" }}>"body"</details> }, None);
        let button = app.node("d-summary").unwrap();
        assert_eq!(button.children[1].text, "Details");
        assert!(button.children[0].extra().svg.contains("m15 18-6-6 6-6"), "chevron-left");
    }
    #[test]
    fn its_open_and_its_summarys_aria_follow_signals() {
        use crate::elements::html_global::follows;
        follows(false, true, |open| view! { <details open={move || open.get()}><summary>"S"</summary>"body"</details> }, || view! { <details open={true}><summary>"S"</summary>"body"</details> });
        follows(
            None,
            Some(true),
            |open| view! { <details open={crate::props::Prop::maybe(move || open.get())}><summary>"S"</summary>"body"</details> },
            || view! { <details open={true}><summary>"S"</summary>"body"</details> },
        );
        follows(
            String::from("a"),
            String::from("b"),
            |label| view! { <details><summary aria-label={move || crate::elements::AttrValue::Text(label.get().into())}>"S"</summary>"body"</details> },
            || view! { <details><summary aria-label="b">"S"</summary>"body"</details> },
        );
        follows(String::from("ltr"), String::from("rtl"), |dir| view! { <details dir={move || dir.get()}>"body"</details> }, || view! { <details dir="rtl">"body"</details> });
    }

    #[test]
    fn its_buttons_id_follows_its_id() {
        let id = signal(String::from("a"));
        let mut app = Headless::new(move || view! { <details id={move || id.get()}><summary>"S"</summary>"body"</details> }, None);
        assert!(app.node("a-summary").is_some());
        id.set(String::from("b"));
        app.advance(std::time::Duration::ZERO);
        assert!(app.node("b-summary").is_some() && app.node("a-summary").is_none());
    }

    #[test]
    fn its_buttons_label_follows_what_its_summary_holds() {
        crate::elements::html_global::follows(
            1,
            3,
            |count| view! { <details><summary>{move || (0..count.get()).map(|n| n.to_string()).collect::<String>()}</summary>"body"</details> },
            || view! { <details><summary>"012"</summary>"body"</details> },
        );
    }

    #[test]
    fn its_summarys_reactive_class_shows_nowhere() {
        crate::elements::html_global::follows(
            String::from("p-2"),
            String::from("p-2 md:p-4"),
            |class| view! { <details><summary class={move || class.get()}>"S"</summary>"body"</details> },
            || view! { <details><summary class="p-2 md:p-4">"S"</summary>"body"</details> },
        );
    }
}