//! `<Breadcrumb items separator>` (packages/core/src/extra-controls.ts): the trail to the current
//! page, a row of labels with a separator between them. An item with `onClick` that is not the last
//! is a button; the last is the current page. Right to left, a text separator mirrors as it shapes
//! and an element one is turned to point along the trail.
//! Differs from TSX: a `separator` given as a `Node` built already stands in one gap at a time, so a trail of more than two items refuses it (a node shows in one place; markup written in place or a closure shows in every gap, as in TSX).
use super::checkbox::prop_text;
use super::sheet::{app_id, part, with_id};
use super::toast::PressHandler;
use super::{Pressable, Text, View};
use crate::dom::kind::Kind;
use crate::dom::{self, El, Node};
use crate::elements::{ControlProps, ElementProps, tag};
use crate::props::{IntoProp, Prop, create};
use crate::reactive::untrack;
use crate::style::{Style, StyleKey, StyleValue, tokens};
use crate::surface::props;
use crate::view::{dynamic, follow};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides, Transform};

crate::options! {
    /// One step of the trail (`{ label: "Docs", onClick }`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct BreadcrumbItem {
        pub label: String,
        pub disabled: bool,
        pub on_click: Option<PressHandler> as onClick,
    }
}

impl BreadcrumbItem {
    pub fn new(label: impl Into<String>) -> Self {
        Self { label: label.into(), ..Self::default() }
    }
}

/// What stands between two items: text (`"/"`, `"›"`, a number, or a signal or closure giving
/// one) in the muted ink, or an element. Markup (`separator={<Icon name="chevron-right" />}`) or a
/// closure building an element (`separator={|| <Icon .. />}`) shows between every two items, as
/// TSX shows the same element in each gap; a `Node` built already stands in one gap at a time,
/// carried from each build of the trail to the next, so a trail of more than two items refuses it.
pub enum Separator {
    Text(Prop<String>),
    Element(BuiltSeparator),
    Build(Rc<dyn Fn() -> Node>),
    /// Markup, built for each gap (what is reactive inside it binds as it is built).
    Markup(Rc<dyn Fn() -> Node>),
}

/// A separator built already: the gap holding it now, if any, and whether that gap's node (the
/// mirroring box right to left) goes with the build of the trail that made it.
pub struct BuiltSeparator {
    node: Node,
    at: Cell<Option<(dom::Key, bool)>>,
}

impl BuiltSeparator {
    /// A build of the trail starts: the separator leaves the gap of the last one (before that one
    /// goes, which would take it); `next`, whether this build's gap has a node of its own, if it
    /// has a gap. From the trail's own node into a gap's own (turned right to left), no batch can
    /// move it out of a node that stays into a new one: the window's tree goes whole
    /// (`Dom::replace_for`).
    fn leave(&self, next: Option<bool>) {
        let Some((anchor, own_node)) = self.at.take() else {
            return;
        };
        dom::with(|dom| {
            if next == Some(true) && !own_node && self.node.keys().iter().any(|&key| dom.get(key).is_some_and(El::live)) {
                dom.replace_for(anchor);
            }
            dom.replace_children(anchor, Vec::new());
        });
    }

    /// This build's gap, holding the separator.
    fn place(&self, own_node: bool) -> Node {
        let anchor = crate::dom::Element::fragment(None);
        dom::with(|dom| dom.append(anchor.key(), self.node.keys()));
        self.at.set(Some((anchor.key(), own_node)));
        anchor.into_node()
    }
}

/// What `separator` takes: text, a number, an element, or a closure building one.
pub trait IntoSeparator<M> {
    fn into_separator(self) -> Separator;
}

/// What tells `IntoSeparator`'s impls apart.
#[doc(hidden)]
pub mod separator_kinds {
    pub struct Words;
    pub struct Number;
    pub struct Built;
    pub struct Builds;
}
use separator_kinds::{Builds, Built, Number, Words};

impl<T: IntoProp<Prop<String>>> IntoSeparator<Words> for T {
    fn into_separator(self) -> Separator {
        Separator::Text(self.into_prop())
    }
}

impl<T: IntoProp<Prop<f64>>> IntoSeparator<Number> for T {
    fn into_separator(self) -> Separator {
        Separator::Text(self.into_prop().map(|number| crate::props::number(number).to_string()))
    }
}

impl IntoSeparator<Built> for Node {
    fn into_separator(self) -> Separator {
        Separator::Element(BuiltSeparator { node: self, at: Cell::new(None) })
    }
}

// Only closures giving an element: one giving text is text (`Words`).
impl<F: Fn() -> Node + 'static> IntoSeparator<Builds> for F {
    fn into_separator(self) -> Separator {
        Separator::Build(Rc::new(self))
    }
}

/// Markup, built again for each gap.
impl<F: Fn() -> Node + 'static> IntoSeparator<crate::props::markers::Written> for crate::view::Markup<F> {
    fn into_separator(self) -> Separator {
        Separator::Markup(Rc::new(self.0))
    }
}

/// What a Breadcrumb's builder holds beside its element.
#[derive(Default)]
pub struct BreadcrumbState {
    items: Option<Prop<Vec<BreadcrumbItem>>>,
    separator: Option<Separator>,
}

static LOOK: LazyLock<Style> =
    LazyLock::new(|| Style::new().with(StyleKey::Direction, "row").with(StyleKey::Align, "center").with(StyleKey::Gap, 4));

static ITEM: LazyLock<Style> = LazyLock::new(|| {
    let padding = Sides { top: Some(2.into()), right: Some(4.into()), bottom: Some(2.into()), left: Some(4.into()) };
    Style::new()
        .with(StyleKey::Padding, StyleValue::Sides(Shared::new(padding)))
        .with(StyleKey::Radius, tokens::RADIUS_SM)
        .with(StyleKey::Background, "#00000000")
        .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
});

static MIRRORED: LazyLock<Style> = LazyLock::new(|| {
    Style::new().with(StyleKey::Transform, StyleValue::Transform(Shared::new(Transform { scale_x: Some(-1.0), ..Transform::default() })))
});

tag!(BreadcrumbTag, "Breadcrumb", Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Breadcrumb", "row") }, [OWN], state = BreadcrumbState);

pub type BreadcrumbProps = ElementProps<BreadcrumbTag>;

props! {
    impl ElementProps<BreadcrumbTag> => OWN {
        /// The trail, from the root to the current page.
        {list: BreadcrumbItem}
        pub fn items(mut self, items: impl IntoProp<Prop<Vec<BreadcrumbItem>>>) -> Self {
            self.state.items = Some(items.into_prop());
            self
        }

        /// What stands between two items ("/").
        pub fn separator<M>(mut self, separator: impl IntoSeparator<M>) -> Self {
            self.state.separator = Some(separator.into_separator());
            self
        }

        /// It shows its items: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Breadcrumb(props: BreadcrumbProps) -> Node {
    props.render(|root, state| {
        let BreadcrumbState { items, separator } = state;
        let (id, text_direction) = (app_id(root.key()), dom::watched(root.key(), El::text_direction));
        let items = Prop::given_or(items, Vec::new());
        let separator = match separator {
            None => Separator::Text(Prop::Static("/".to_string())),
            Some(Separator::Text(text)) => Separator::Text(text.with_default("/".to_string())),
            Some(separator) => separator,
        };
        root.children(follow(items.zip(text_direction), move |(items, direction)| {
            untrack(|| {
                let rtl = crate::state::direction(direction.as_deref()).is_rtl();
                let count = items.len();
                if let Separator::Element(built) = &separator {
                    assert!(count <= 2, "{ONE_GAP}");
                    built.leave((count == 2).then_some(rtl));
                }
                let mut nodes = Vec::with_capacity(count * 2);
                for (index, item) in items.into_iter().enumerate() {
                    if index > 0 {
                        nodes.push(between(&separator, part(&id, format_args!("separator-{index}")), rtl));
                    }
                    nodes.push(crumb(item, index + 1 == count, part(&id, format_args!("item-{index}"))));
                }
                nodes
            })
        }));
        root.into_node()
    })
}

/// Why an element built once is refused where it would have to show in more than one gap.
const ONE_GAP: &str =
    "tarve: Breadcrumb `separator` given as a `Node` built already can stand in one gap at a time, and more than two items have more; write the markup in place (`separator={<Icon .. />}`) or a closure building it (`separator={|| <Icon .. />}`) to show it between every two items";

fn between(separator: &Separator, id: Option<Prop<String>>, rtl: bool) -> Node {
    let element = match separator {
        Separator::Text(text) => {
            let text = text.clone();
            return create(Text, move |p| with_id(p, id).size(13).color("var(--muted-foreground)").children(move || prop_text(text)));
        }
        Separator::Element(built) => built.place(rtl),
        Separator::Build(build) => {
            let build = build.clone();
            dynamic(move || build())
        }
        Separator::Markup(build) => build(),
    };
    if !rtl {
        return element;
    }
    create(View, move |p| with_id(p, id).style(MIRRORED.clone()).children(move || element))
}

fn crumb(item: BreadcrumbItem, current: bool, id: Option<Prop<String>>) -> Node {
    let BreadcrumbItem { label, disabled, on_click } = item;
    match on_click.filter(|_| !current) {
        Some(on_click) => create(Pressable, move |p| {
            let p = with_id(p, id);
            let p = if disabled { p.disabled(true) } else { p };
            let color = if disabled { "var(--disabled-foreground)" } else { "var(--muted-foreground)" };
            p.control(ControlProps::new("button").label(label.clone()))
                .onClick(move |_| on_click.call())
                .style(ITEM.clone())
                .children(move || create(Text, move |p| p.size(13).color(color).children(move || label)))
        }),
        None => create(Text, move |p| {
            let (weight, color) = if current { (500, "var(--foreground)") } else { (400, "var(--muted-foreground)") };
            with_id(p, id).size(13).weight(weight).color(color).children(move || label)
        }),
    }
}

#[cfg(test)]
mod tests {
    use crate::components::sheet::assert_follows;
    use crate::prelude::*;
    use crate::style::{Style, StyleKey};
    use crate::testing::Headless;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn its_props_follow_signals() {
        let item = |label: &str| BreadcrumbItem::new(label);
        assert_follows(vec![item("A")], vec![item("A"), item("B")], |items| view! { <Breadcrumb id="crumbs" items={items} /> });
        assert_follows(String::from("ltr"), String::from("rtl"), move |direction| {
            view! { <Breadcrumb id="crumbs" items={vec![item("A"), item("B")]} separator="›" style={move || Style::new().with(StyleKey::TextDirection, direction.get())} /> }
        });
        assert_follows(String::from("/"), String::from("›"), move |separator| view! { <Breadcrumb id="crumbs" items={vec![item("A"), item("B")]} separator={separator} /> });
        assert_follows(2.0, 3.0, move |separator: Prop<f64>| view! { <Breadcrumb id="crumbs" items={vec![item("A"), item("B")]} separator={separator} /> });
    }

    #[test]
    fn a_number_separator_is_text() {
        let mut view = Headless::new(|| view! { <Breadcrumb items={[{ label: "A" }, { label: "B" }]} separator={2} /> }, None);
        assert_eq!(view.document()["root"]["children"][0]["children"][1]["text"], "2");
    }

    #[test]
    fn a_built_separator_stands_between_every_two_items() {
        let items = vec![BreadcrumbItem::new("A"), BreadcrumbItem::new("B"), BreadcrumbItem::new("C")];
        let mut view = Headless::new(
            move || view! { <Breadcrumb id="crumbs" items={items.clone()} separator={|| <Icon name="chevron-right" />} style={{ textDirection: "rtl" }} /> },
            None,
        );
        let document = view.document();
        let trail = document["root"]["children"][0]["children"].as_array().cloned().unwrap_or_default();
        assert_eq!(trail.len(), 5);
        for (at, gap) in [(1, 1), (3, 2)] {
            assert_eq!(trail[at]["id"], format!("crumbs-separator-{gap}"));
            assert_eq!(trail[at]["children"][0]["kind"], "svg");
        }
    }

    /// TSX's form: markup as the separator, built again for each gap, also as the items change.
    #[test]
    fn a_markup_separator_stands_between_every_two_items() {
        let slot = Rc::new(Cell::new(None));
        let handle = slot.clone();
        let mut view = Headless::new(
            move || {
                let items = signal(vec![BreadcrumbItem::new("A"), BreadcrumbItem::new("B"), BreadcrumbItem::new("C")]);
                handle.set(Some(items));
                view! { <Breadcrumb id="crumbs" items={items} separator={<Icon name="chevron-right" />} /> }
            },
            None,
        );
        let kinds = |view: &mut Headless| {
            let document = view.document();
            let trail = document["root"]["children"][0]["children"].as_array().cloned().unwrap_or_default();
            trail.iter().map(|node| node["kind"].as_str().unwrap_or_default().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(kinds(&mut view), ["text", "svg", "text", "svg", "text"]);
        let items = slot.get().expect("the view made its signal");
        items.set(vec![BreadcrumbItem::new("A"), BreadcrumbItem::new("B")]);
        view.advance(std::time::Duration::ZERO);
        assert_eq!(kinds(&mut view), ["text", "svg", "text"]);
        items.set(vec![BreadcrumbItem::new("A"), BreadcrumbItem::new("B"), BreadcrumbItem::new("C"), BreadcrumbItem::new("D")]);
        view.advance(std::time::Duration::ZERO);
        assert_eq!(kinds(&mut view), ["text", "svg", "text", "svg", "text", "svg", "text"]);
    }

    /// A separator built already stands in the one gap of each build of the trail: as the items
    /// change, as the gap goes and comes back, and as the direction turns.
    #[test]
    fn an_element_built_once_goes_from_gap_to_gap() {
        let items = signal(vec![BreadcrumbItem::new("A"), BreadcrumbItem::new("B")]);
        let direction = signal(String::from("ltr"));
        let mut view = Headless::new(
            move || {
                let icon = view! { <Icon id="sep" name="chevron-right" /> };
                view! { <Breadcrumb id="bc" items={items} separator={icon} style={move || Style::new().with(StyleKey::TextDirection, direction.get())} /> }
            },
            None,
        );
        let trail = |view: &mut Headless| {
            let document = view.document();
            let text = document.to_string();
            (text.matches("\"sep\"").count(), text.contains("\"C\""))
        };
        assert_eq!(trail(&mut view), (1, false));
        let steps: [(&[&str], &str, (usize, bool)); 7] = [
            (&["A", "C"], "ltr", (1, true)),
            (&["C"], "ltr", (0, true)),
            (&["A", "C"], "ltr", (1, true)),
            (&["A", "C"], "rtl", (1, true)),
            (&["B", "C"], "rtl", (1, true)),
            (&["C"], "rtl", (0, true)),
            (&["A", "C"], "ltr", (1, true)),
        ];
        for (labels, side, shown) in steps {
            items.set(labels.iter().map(|label| BreadcrumbItem::new(*label)).collect());
            direction.set(side.to_string());
            view.advance(std::time::Duration::ZERO);
            assert_eq!(trail(&mut view), shown, "{labels:?} {side}");
        }
    }

    #[test]
    #[should_panic(expected = "write the markup in place (`separator={<Icon .. />}`)")]
    fn an_element_built_once_refuses_more_than_one_gap() {
        Headless::new(
            || {
                let icon = view! { <Icon name="chevron-right" /> };
                view! { <Breadcrumb items={[{ label: "A" }, { label: "B" }, { label: "C" }]} separator={icon} /> }
            },
            None,
        );
    }

    #[test]
    fn an_item_with_on_click_is_a_button_but_the_current_one() {
        let pressed = Rc::new(Cell::new(0));
        let count = pressed.clone();
        let mut view = Headless::new(
            move || {
                let count = count.clone();
                view! {
                    <Breadcrumb id="crumbs" items={[
                        { label: "Home", onClick: move || count.set(count.get() + 1) },
                        { label: "Page", onClick: move || {} },
                    ]} />
                }
            },
            None,
        );
        let document = view.document();
        let trail = &document["root"]["children"][0];
        assert_eq!(trail["children"][0]["kind"], "pressable");
        assert_eq!(trail["children"][0]["control"]["label"], "Home");
        assert_eq!(trail["children"][1]["text"], "/");
        assert_eq!(trail["children"][2]["kind"], "text");
        assert_eq!(trail["children"][2]["id"], "crumbs-item-1");
        view.fire(&[0, 0], "onClick", &[]).unwrap();
        assert_eq!(pressed.get(), 1);
    }

    #[test]
    fn items_follow_a_signal() {
        let items = signal(vec![BreadcrumbItem::new("A")]);
        let mut view = Headless::new(move || view! { <Breadcrumb items={items} separator="›" /> }, None);
        assert_eq!(view.document()["root"]["children"][0]["children"].as_array().map(Vec::len), Some(1));
        items.set(vec![BreadcrumbItem::new("A"), BreadcrumbItem::new("B")]);
        view.advance(std::time::Duration::ZERO);
        let document = view.document();
        assert_eq!(document["root"]["children"][0]["children"][1]["text"], "›");
        assert_eq!(document["root"]["children"][0]["children"][2]["text"], "B");
    }
}
