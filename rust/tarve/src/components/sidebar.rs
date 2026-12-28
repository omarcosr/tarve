//! `<Sidebar items value collapsed width collapsedWidth header footer onValueChange
//! onCollapsedChange>` (packages/core/src/advanced-controls.ts): a column of navigation items (a
//! toggle each, the one whose value is `value` checked) under a header and a collapse button, a
//! footer under them. Collapsed, it narrows to `collapsedWidth` and each item shows its icon (or
//! its label's initial) alone; the app holds `value` and `collapsed`. Header and footer are built
//! each time it expands and disposed when it collapses, as TSX mounts them; items are kept by value
//! as `items` changes.
//! Differs from TSX: an item's `badge`, and a `header` or `footer` given as a `Node` built already, are built once and kept while it is collapsed (TSX mounts them afresh each time it expands).
use super::part_ids::{Part, own_part, part_ids};
use super::resizable::memo;
use super::tabs::{ItemContent, keyed_rows, shown};
use super::{Button, Column, Icon, Pressable, Row, Scroll, Text};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, D_STYLE, El, Element, Key, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::props::markers::Written;
use crate::props::{Callback, ChildrenFn, IntoProp, Prop, create};
use crate::reactive::{Signal, effect, on_cleanup, untrack};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use crate::view::{Markup, View, dynamic};
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides, StyleValue};

crate::options! {
    /// One item of a Sidebar (`{ value: "inbox", label: "Inbox", icon: "mail", badge: <Text>"3"</Text> }`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct SidebarItem {
        pub value: String,
        pub label: String,
        pub icon: Option<String>,
        pub disabled: bool,
        pub badge: ItemContent,
    }
}

/// What `header` or `footer` shows (TSX `Child`): text or a number (fixed, or a signal or closure
/// giving one), or an element. Markup (`header={<Text>"Mail"</Text>}`) or a closure building an
/// element is built each time it expands; a `Node` built already is kept while it is collapsed.
pub enum SidebarSlot {
    Text(Prop<String>),
    Element(Node),
    Build(ChildrenFn),
}

/// What `header` and `footer` take: text, a number, an element, or a closure building one.
pub trait IntoSidebarSlot<M> {
    fn into_slot(self) -> SidebarSlot;
}

/// What tells `IntoSidebarSlot`'s impls apart.
#[doc(hidden)]
pub mod slot_kinds {
    pub struct Words;
    pub struct Number;
    pub struct Built;
    pub struct Builds;
}
use slot_kinds::{Builds, Built, Number, Words};

impl<T: IntoProp<Prop<String>>> IntoSidebarSlot<Words> for T {
    fn into_slot(self) -> SidebarSlot {
        SidebarSlot::Text(self.into_prop())
    }
}

impl<T: IntoProp<Prop<f64>>> IntoSidebarSlot<Number> for T {
    fn into_slot(self) -> SidebarSlot {
        SidebarSlot::Text(self.into_prop().map(|number| crate::props::number(number).to_string()))
    }
}

impl IntoSidebarSlot<Built> for Node {
    fn into_slot(self) -> SidebarSlot {
        SidebarSlot::Element(self)
    }
}

// Only closures giving an element: one giving text is text (`Words`).
impl<F: Fn() -> Node + 'static> IntoSidebarSlot<Builds> for F {
    fn into_slot(self) -> SidebarSlot {
        let build = Rc::new(self);
        SidebarSlot::Build(ChildrenFn::new(move || {
            let build = build.clone();
            dynamic(move || build())
        }))
    }
}

impl<F: Fn() -> Node + 'static> IntoSidebarSlot<Written> for Markup<F> {
    fn into_slot(self) -> SidebarSlot {
        SidebarSlot::Build(ChildrenFn::new(self.0))
    }
}

/// What a Sidebar's builder holds beside its element.
#[derive(Default)]
pub struct SidebarState {
    items: Option<Prop<Vec<SidebarItem>>>,
    value: Option<Prop<String>>,
    collapsed: Option<Prop<bool>>,
    width: Option<Prop<f64>>,
    collapsed_width: Option<Prop<f64>>,
    header: Option<SidebarSlot>,
    footer: Option<SidebarSlot>,
    on_value_change: Option<Callback<String>>,
    on_collapsed_change: Option<Callback<bool>>,
}

/// Its width now (`width`, or `collapsedWidth` while collapsed), under its own style.
static WIDTH: AttrDef = AttrDef { name: "width", apply: |_, _| {} };

fn sides(top: Option<f64>, right: Option<f64>, bottom: Option<f64>, left: Option<f64>) -> StyleValue {
    StyleValue::Sides(Shared::new(Sides { top: top.map(Into::into), right: right.map(Into::into), bottom: bottom.map(Into::into), left: left.map(Into::into) }))
}

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Direction, "column")
        .with(StyleKey::Gap, 8)
        .with(StyleKey::Height, "100%")
        .with(StyleKey::Padding, 8)
        .with(StyleKey::Background, ThemeColor::Card)
        .with(StyleKey::BorderWidth, sides(None, Some(1.0), None, None))
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Shrink, 0)
});

fn look(el: &El) -> Style {
    LOOK.clone().with(StyleKey::Width, el.attr(WIDTH.name).and_then(|value| value.as_number()).unwrap_or(248.0))
}

tag!(SidebarTag, "Sidebar", Kind { defaults: Some(look), ..Kind::block("Sidebar", "column") }, [OWN], state = SidebarState);

pub type SidebarProps = ElementProps<SidebarTag>;

props! {
    impl ElementProps<SidebarTag> => OWN {
        /// The items (`[{ value, label, icon, disabled, badge }]`), their values unique.
        {list: SidebarItem}
        pub fn items(mut self, items: impl IntoProp<Prop<Vec<SidebarItem>>>) -> Self {
            self.state.items = Some(items.into_prop());
            self
        }

        /// The current item's value.
        pub fn value(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        pub fn collapsed(mut self, collapsed: impl IntoProp<Prop<bool>>) -> Self {
            self.state.collapsed = Some(collapsed.into_prop());
            self
        }

        /// 248 by default.
        pub fn width(mut self, width: impl IntoProp<Prop<f64>>) -> Self {
            self.state.width = Some(width.into_prop());
            self
        }

        /// The width while collapsed (64 by default).
        pub fn collapsedWidth(mut self, width: impl IntoProp<Prop<f64>>) -> Self {
            self.state.collapsed_width = Some(width.into_prop());
            self
        }

        /// Beside the collapse button, while it is expanded.
        pub fn header<M>(mut self, header: impl IntoSidebarSlot<M>) -> Self {
            self.state.header = Some(header.into_slot());
            self
        }

        /// Under the items, while it is expanded.
        pub fn footer<M>(mut self, footer: impl IntoSidebarSlot<M>) -> Self {
            self.state.footer = Some(footer.into_slot());
            self
        }

        /// An item was pressed: its value.
        pub fn onValueChange(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_value_change = Some(Callback::new(f));
            self
        }

        /// The collapse button asks to collapse (`true`) or expand.
        pub fn onCollapsedChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_collapsed_change = Some(Callback::new(f));
            self
        }

        /// What it holds is `items`, `header` and `footer`: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

static ITEMS: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Width, "100%"));
static LIST: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Width, "100%").with(StyleKey::Shrink, 0));
static ITEM: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::MinHeight, 38)
        .with(StyleKey::Align, "center")
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
});

/// `node`, there while `show` holds; kept while it is not.
fn shown_while(node: Node, show: Prop<bool>) -> Node {
    let read = match show {
        Prop::Static(true) => return node,
        Prop::Static(false) => return Node::empty(),
        Prop::Dynamic(read) => read,
    };
    let anchor = Element::fragment(None);
    let key = anchor.key();
    let region = effect(move || {
        let keys = if read() { node.keys().to_vec() } else { Vec::new() };
        untrack(|| dom::with(|dom| dom.replace_children(key, keys)));
    });
    dom::with(|dom| {
        if let Some(el) = dom.get_mut(key) {
            el.set_owner(Some(region.id()));
        }
    });
    anchor.into_node()
}

/// What `build` makes while `show` holds, built again each time it turns true. `show` reads the
/// memo of `collapsed`, which tells only when it turns: no memo of its own (`checkbox::when`'s).
fn built_while(show: Prop<bool>, build: impl Fn() -> Node + 'static) -> Node {
    match show {
        Prop::Static(true) => build(),
        Prop::Static(false) => Node::empty(),
        Prop::Dynamic(read) => (move || read().then(|| untrack(&build))).into_node(),
    }
}

/// `slot` while `show` holds: built each time it turns true, but a `Node` built already, kept.
fn slot_while(slot: SidebarSlot, show: Prop<bool>) -> Node {
    match slot {
        SidebarSlot::Element(node) => shown_while(node, show),
        SidebarSlot::Build(build) => built_while(show, move || build.build()),
        SidebarSlot::Text(Prop::Static(text)) => built_while(show, move || text.clone().into_node()),
        // Left out, it shows nothing, as TSX's `undefined`.
        SidebarSlot::Text(text) => built_while(show, move || {
            let text = text.clone();
            (move || text.present()).into_node()
        }),
    }
}

/// A region holding the elements `keys` names now, which it neither builds nor disposes. Made with
/// its row, it lets them go when the row goes, before the row's elements are disposed: a badge
/// the app keeps stays.
fn holding(keys: impl Fn() -> Vec<Key> + 'static) -> Node {
    let node = shown(keys);
    let anchor = node.keys()[0];
    on_cleanup(move || {
        dom::with(|dom| dom.replace_children(anchor, Vec::new()));
    });
    node
}

/// What every item reads.
#[derive(Clone)]
struct Rows {
    part: Part,
    value: Prop<Option<String>>,
    collapsed: Prop<bool>,
    on_value_change: Option<Callback<String>>,
}

#[allow(non_snake_case)]
pub fn Sidebar(props: SidebarProps) -> Node {
    props.render(|root, state| {
        let SidebarState { items, value, collapsed, width, collapsed_width, header, footer, on_value_change, on_collapsed_change } = state;
        let part: Part = Rc::new(part_ids(&root));
        let collapsed = memo(Prop::given_or(collapsed, false));
        let expanded = collapsed.clone().map(|collapsed| !collapsed);
        let (width, collapsed_width) = (Prop::given_or(width, 248.0), Prop::given_or(collapsed_width, 64.0));
        let shown_width = width.zip(collapsed_width).zip(collapsed.clone()).map(|((width, collapsed_width), collapsed)| {
            assert!(
                [width, collapsed_width].iter().all(|width| width.is_finite() && *width > 0.0),
                "tarve: Sidebar widths must be finite and greater than zero"
            );
            if collapsed { collapsed_width } else { width }
        });
        root.attr_marking(&WIDTH, shown_width, D_STYLE);
        let value = memo(Prop::given(value));

        let toggle = {
            let id = part("toggle");
            let collapsed = collapsed.clone();
            let mark = collapsed.clone().map(|collapsed| if collapsed { ">" } else { "<" }.to_string());
            create(Button, move |p| {
                let p = match id {
                    Some(id) => p.id(id),
                    None => p,
                };
                p.variant("ghost")
                    .size("sm")
                    .onClick(move |_| {
                        if let Some(on_collapsed_change) = &on_collapsed_change {
                            on_collapsed_change.call(!untrack(|| collapsed.get()));
                        }
                    })
                    .children(move || super::checkbox::prop_text(mark))
            })
        };
        let header = header.map(|header| slot_while(header, expanded.clone()));
        let top = create(Row, move |p| p.justify("between").gap(8).children(move || (header, toggle)));

        let rows = Rows { part: part.clone(), value, collapsed, on_value_change };
        let list = {
            let id = part("items");
            let items = Prop::given_or(items, Vec::new());
            create(Scroll, move |p| {
                let p = match id {
                    Some(id) => p.id(id),
                    None => p,
                };
                p.flex(1).style(ITEMS.clone()).children(move || {
                    create(Column, move |p| {
                        let each = move || {
                            let items = items.get();
                            let mut values: Vec<&str> = items.iter().map(|item| item.value.as_str()).collect();
                            values.sort_unstable();
                            values.dedup();
                            assert!(values.len() == items.len(), "tarve: Sidebar item values must be unique");
                            items
                        };
                        p.gap(2).style(LIST.clone()).children(move || keyed_rows(each, |item: &SidebarItem| item.value.clone(), SidebarItem::eq, move |item| item_row(item, rows.clone())))
                    })
                })
            })
        };
        let footer = footer.map(|footer| slot_while(footer, expanded));
        root.children((top, list, footer));
        root.into_node()
    })
}

/// One item (kept as it changes, `item` holding it as it is now): a toggle showing its icon and
/// label (its icon or initial alone while collapsed) and its badge.
fn item_row(item: Signal<SidebarItem>, rows: Rows) -> Node {
    let own = item.with_untracked(|item| item.value.clone());
    let Rows { part, value, collapsed, on_value_change } = rows;
    let chosen = {
        let own = own.clone();
        memo(value.map(move |value| value.as_deref() == Some(own.as_str())))
    };
    let id = own_part(&part, "item", &own);
    let icon_id = own_part(&part, "icon", &own);
    let padding = collapsed.clone().map(|collapsed| {
        let inset = if collapsed { 6.0 } else { 10.0 };
        sides(None, Some(inset), None, Some(inset))
    });
    let justify = collapsed.clone().map(|collapsed| if collapsed { "center" } else { "between" });
    let background = chosen.clone().map(|chosen| if chosen { StyleValue::from(ThemeColor::Muted) } else { StyleValue::from("#00000000") });
    let control = {
        let chosen = chosen.clone();
        Prop::Dynamic(Rc::new(move || {
            let label = item.with(|item| item.label.clone());
            AttrValue::shared(ControlProps { label: label.into(), checked: Some(chosen.get()), ..ControlProps::new("toggle") })
        }))
    };
    let badge = {
        let collapsed = collapsed.clone();
        holding(move || if collapsed.get() { Vec::new() } else { item.with(|item| item.badge.keys()) })
    };
    create(Pressable, move |p| {
        let p = match id {
            Some(id) => p.id(id),
            None => p,
        };
        let p = p.disabled(move || item.with(|item| item.disabled));
        p.element().attr(&CONTROL, control);
        p.onClick(move |_| {
            if let Some(on_value_change) = &on_value_change {
                on_value_change.call(own.clone());
            }
        })
        .style(ITEM.clone())
        .style_key(StyleKey::Padding, padding)
        .style_key(StyleKey::Justify, justify)
        .style_key(StyleKey::Background, background)
        .children(move || {
            let leading = move || {
                let (collapsed, item, icon_id) = (collapsed.get(), item.get(), icon_id.clone());
                untrack(move || leading(item, collapsed, icon_id))
            };
            (leading, badge)
        })
    })
}

/// What an item shows before its badge: its icon and label, its icon or initial alone while collapsed.
fn leading(item: SidebarItem, collapsed: bool, icon_id: Option<Prop<String>>) -> Node {
    let SidebarItem { label, icon, disabled, .. } = item;
    let foreground = if disabled { "var(--disabled-foreground)" } else { "var(--foreground)" };
    let icon = icon.map(|name| {
        create(Icon, move |p| {
            let p = match icon_id {
                Some(id) => p.id(id),
                None => p,
            };
            p.name(name).size(16).color(foreground)
        })
    });
    if collapsed {
        icon.unwrap_or_else(|| {
            let initial: String = label.chars().next().map(|first| first.to_uppercase().collect()).unwrap_or_default();
            create(Text, move |p| p.weight(500).color(foreground).children(move || initial))
        })
    } else {
        let text = create(Text, move |p| p.weight(500).color(foreground).children(move || label));
        create(Row, move |p| p.gap(8).children(move || (icon, text)))
    }
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::{Value, json};
    use std::cell::RefCell;
    use std::rc::Rc;
    use tarve_native::host::{Click, Event, Node as NativeNode};

    fn style(node: &NativeNode, key: &str) -> Value {
        node.style.to_json().get(key).cloned().unwrap_or(Value::Null)
    }

    fn click(app: &mut Headless, id: &str) {
        app.send(Event::Click(Click::of(id.to_string())), false);
    }

    fn checked(app: &mut Headless, id: &str) -> Option<bool> {
        app.node(id).unwrap().extra().control.clone().unwrap().checked
    }

    #[test]
    fn its_header_and_footer_start_afresh_each_time_it_expands() {
        use crate::components::modal::tests::{counted, path_of, starts_afresh};
        starts_afresh(|open, counts| view! { <Sidebar collapsed={move || !open.get()} footer={move || counted(counts.clone())} /> });
        let expanded = signal(true);
        let mut app = Headless::new(move || view! { <Sidebar collapsed={move || !expanded.get()} header={<input id="f" defaultValue="a" />} /> }, None);
        let path = path_of(&mut app, "f").expect("the field shows");
        app.fire(&path, "onChange", &[json!("typed")]).unwrap();
        app.advance(std::time::Duration::ZERO);
        let value = |app: &mut Headless| app.node("f").and_then(|node| node.extra().value.clone());
        assert_eq!(value(&mut app).as_deref(), Some("typed"));
        expanded.set(false);
        app.advance(std::time::Duration::ZERO);
        assert!(app.node("f").is_none());
        expanded.set(true);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(value(&mut app).as_deref(), Some("a"), "markup starts afresh too");
    }

    #[test]
    fn a_header_left_out_shows_nothing_and_a_node_is_kept_while_collapsed() {
        let (shown, collapsed) = (signal(None::<String>), signal(false));
        let mut app = Headless::new(
            move || {
                let kept = view! { <Text id="kept">"v1"</Text> };
                view! { <Sidebar id="side" collapsed={collapsed} header={move || shown.get()} footer={kept} /> }
            },
            None,
        );
        let text = |app: &mut Headless| app.node("side").unwrap().children[0].children.iter().map(|node| node.text.clone()).collect::<Vec<_>>();
        assert_eq!(text(&mut app), ["<"], "left out, no header");
        shown.set(Some("Mail".into()));
        app.advance(std::time::Duration::ZERO);
        assert_eq!(text(&mut app), ["Mail", "<"]);
        let kept = crate::dom::with(|dom| dom.key_of("kept"));
        collapsed.set(true);
        app.advance(std::time::Duration::ZERO);
        assert!(app.node("kept").is_none());
        collapsed.set(false);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(crate::dom::with(|dom| dom.key_of("kept")), kept, "a node given is kept while collapsed");
        assert_eq!(app.node("kept").unwrap().text, "v1");
    }

    #[test]
    fn collapsing_narrows_it_and_hides_its_header_footer_and_badges() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let heard = events.clone();
        let mut app = Headless::new(
            move || {
                let value = signal("home".to_string());
                let collapsed = signal(false);
                let (on_value, on_collapsed) = (heard.clone(), heard);
                view! {
                    <Sidebar id="side" value={value} collapsed={collapsed} header={<Text id="head">"Mail"</Text>} footer={<Text id="foot">"v1"</Text>}
                        items={[{ value: "home", label: "Home", icon: "search", badge: <Text id="badge">"3"</Text> }, { value: "settings", label: "settings" }]}
                        onValueChange={move |next: String| { on_value.borrow_mut().push(format!("side:{next}")); value.set(next); }}
                        onCollapsedChange={move |next| { on_collapsed.borrow_mut().push(format!("collapsed:{next}")); collapsed.set(next); }} />
                }
            },
            None,
        );
        let side = app.node("side").unwrap();
        assert_eq!(style(&side, "width"), json!(248));
        assert_eq!(app.node("side-items").unwrap().kind_name(), "scroll");
        assert_eq!(app.node("side-icon-home").unwrap().kind_name(), "svg");
        assert_eq!((checked(&mut app, "side-item-home"), checked(&mut app, "side-item-settings")), (Some(true), Some(false)));
        assert_eq!(app.node("side-item-home").unwrap().extra().control.clone().unwrap().role, "toggle");

        click(&mut app, "side-item-settings");
        assert_eq!((checked(&mut app, "side-item-home"), checked(&mut app, "side-item-settings")), (Some(false), Some(true)));

        click(&mut app, "side-toggle");
        assert_eq!(*events.borrow(), ["side:settings", "collapsed:true"]);
        assert_eq!(style(&app.node("side").unwrap(), "width"), json!(64));
        assert_eq!(app.node("side-toggle").unwrap().text, ">");
        assert!(app.node("head").is_none() && app.node("foot").is_none() && app.node("badge").is_none());
        let settings = app.node("side-item-settings").unwrap();
        assert_eq!(style(&settings, "justify"), json!("center"));
        assert_eq!(settings.children[0].text, "S", "the label's initial, upper case");
        assert_eq!(app.node("side-item-home").unwrap().children[0].kind_name(), "svg", "the icon alone");

        click(&mut app, "side-toggle");
        assert_eq!(style(&app.node("side").unwrap(), "width"), json!(248));
        assert_eq!(app.node("head").unwrap().text, "Mail");
        assert_eq!(app.node("foot").unwrap().text, "v1");
        assert_eq!(app.node("badge").unwrap().text, "3");
    }

    #[test]
    fn an_item_changed_keeps_every_row() {
        let item = |value: &str| super::SidebarItem { value: value.into(), label: value.into(), ..super::SidebarItem::default() };
        let items = signal(vec![item("inbox"), item("sent")]);
        let mut app = Headless::new(move || view! { <Sidebar id="side" value="inbox" items={move || items.get()} /> }, None);
        let keys = || ["side-item-inbox", "side-item-sent"].map(|id| crate::dom::with(|dom| dom.key_of(id)));
        let before = keys();
        items.update(|items| items[1].label = "Sent (2)".into());
        app.advance(std::time::Duration::ZERO);
        assert_eq!(keys(), before, "the rows keep their nodes as another item's label changes");
        assert_eq!(app.node("side-item-sent").unwrap().extra().control.clone().unwrap().label, "Sent (2)");
    }

    #[test]
    fn a_moved_changed_and_a_returning_item_show_as_fresh() {
        use super::super::popover::testing::{live, same_as_fresh};
        fn items(spec: &[(&'static str, bool)]) -> Vec<super::SidebarItem> {
            spec.iter()
                .map(|&(value, badge)| super::SidebarItem {
                    value: value.into(),
                    label: value.into(),
                    badge: if badge { crate::props::IntoProp::into_prop(view! { <Text>"3"</Text> }) } else { super::ItemContent::default() },
                    ..super::SidebarItem::default()
                })
                .collect()
        }
        let (app, spec) = live(vec![("inbox", true), ("sent", false), ("drafts", false)], |spec| view! { <Sidebar id="side" value="inbox" items={move || items(&spec.get())} /> });
        spec.set(vec![("sent", true), ("drafts", false), ("inbox", false)]);
        same_as_fresh(app, || view! { <Sidebar id="side" value="inbox" items={items(&[("sent", true), ("drafts", false), ("inbox", false)])} /> });
        let (mut app, spec) = live(vec![("inbox", true), ("sent", false)], |spec| view! { <Sidebar id="side" value="inbox" items={move || items(&spec.get())} /> });
        spec.set(vec![("sent", false)]);
        app.advance(std::time::Duration::ZERO);
        spec.set(vec![("sent", true), ("inbox", true)]);
        same_as_fresh(app, || view! { <Sidebar id="side" value="inbox" items={items(&[("sent", true), ("inbox", true)])} /> });
    }

    #[test]
    fn widths_and_items_follow_their_signals() {
        let slot = Rc::new(RefCell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let (width, narrow, more) = (signal(248.0), signal(64.0), signal(false));
                *handle.borrow_mut() = Some((width, narrow, more));
                view! {
                    <Sidebar id="s" value="b" width={width} collapsedWidth={narrow}
                        items={move || {
                            let mut items = vec![SidebarItem { value: "a".into(), label: "A".into(), icon: None, disabled: false, badge: Default::default() }];
                            if more.get() {
                                items.push(SidebarItem { value: "b".into(), label: "B".into(), icon: None, disabled: false, badge: Default::default() });
                            }
                            items
                        }} />
                }
            },
            None,
        );
        let (width, narrow, more) = *slot.borrow().as_ref().unwrap();
        width.set(200.0);
        narrow.set(40.0);
        more.set(true);
        app.advance(std::time::Duration::ZERO);
        super::super::resizable::tests::same_as_fresh(app, &["s", "s-item-a", "s-item-b"], || {
            view! { <Sidebar id="s" value="b" width={200} collapsedWidth={40} items={[{ value: "a", label: "A" }, { value: "b", label: "B" }]} /> }
        });
    }

    #[test]
    #[should_panic(expected = "Sidebar widths must be finite and greater than zero")]
    fn a_width_of_zero_is_refused() {
        let _app = Headless::new(|| view! { <Sidebar width={0} items={[]} /> }, None);
    }
}
