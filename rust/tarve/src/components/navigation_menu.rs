//! `<NavigationMenu items value openValue onValueChange onOpenValueChange>`
//! (packages/core/src/advanced-controls.ts): a row of menu items. An item without links is chosen
//! by a press (`onValueChange`); one with links opens them under it (`openValue`, as the app holds
//! it), and a press outside or Escape closes them. `value` is the chosen item's or link's value;
//! the item holding it shows as current.
use super::part_ids::{Part, own_part, part_ids};
use super::resizable::memo;
use super::tabs::keyed_rows;
use super::{Column, Icon, Pressable, Text};
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::{El, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{Computed, Signal, computed, untrack};
use crate::style::{Style, StyleKey, tokens};
use crate::surface::props;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides, StyleValue};

crate::options! {
    /// A link under a NavigationMenu item (`{ value: "docs", label: "Docs", description: "Read" }`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct NavigationMenuLink {
        pub value: String,
        pub label: String,
        pub description: Option<String>,
        pub disabled: bool,
    }
}

crate::options! {
    /// One item of a NavigationMenu: chosen itself, or opening its `links`.
    #[derive(Clone, Debug, PartialEq)]
    pub struct NavigationMenuItem {
        pub value: String,
        pub label: String,
        pub disabled: bool,
        pub links: Vec<NavigationMenuLink> => NavigationMenuLink,
    }
}

/// What a NavigationMenu's builder holds beside its element.
#[derive(Default)]
pub struct NavigationMenuState {
    items: Option<Prop<Vec<NavigationMenuItem>>>,
    value: Option<Prop<String>>,
    open_value: Option<Prop<String>>,
    on_value_change: Option<Callback<String>>,
    on_open_value_change: Option<Callback<Option<String>>>,
}

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new().with(StyleKey::Direction, "row").with(StyleKey::Align, "center").with(StyleKey::Gap, 4).with(StyleKey::Position, "relative")
});

tag!(
    NavigationMenuTag,
    "NavigationMenu",
    Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("NavigationMenu", "row") },
    [OWN],
    state = NavigationMenuState
);

pub type NavigationMenuProps = ElementProps<NavigationMenuTag>;

props! {
    impl ElementProps<NavigationMenuTag> => OWN {
        /// The items (`[{ value, label, disabled, links }]`); item values and the values that can be
        /// chosen (links, items without them) unique.
        {list: NavigationMenuItem}
        pub fn items(mut self, items: impl IntoProp<Prop<Vec<NavigationMenuItem>>>) -> Self {
            self.state.items = Some(items.into_prop());
            self
        }

        /// The chosen item's or link's value.
        pub fn value(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        /// The item whose links show.
        pub fn openValue(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.open_value = Some(value.into_prop());
            self
        }

        /// An item or link was chosen: its value.
        pub fn onValueChange(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_value_change = Some(Callback::new(f));
            self
        }

        /// An item asks to show its links, or (`None`) they ask to close.
        pub fn onOpenValueChange(mut self, f: impl Fn(Option<String>) + 'static) -> Self {
            self.state.on_open_value_change = Some(Callback::new(f));
            self
        }

        /// What it holds is `items`: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

fn padding(left: f64, right: f64) -> StyleValue {
    StyleValue::Sides(Shared::new(Sides { left: Some(left.into()), right: Some(right.into()), ..Sides::default() }))
}

fn trigger_look(direct: bool) -> Style {
    Style::new()
        .with(StyleKey::MinHeight, 36)
        .with(StyleKey::Padding, padding(12.0, if direct { 12.0 } else { 8.0 }))
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Gap, 4)
        .with(StyleKey::Align, "center")
        .with(StyleKey::Justify, "center")
        .with(StyleKey::Radius, tokens::RADIUS_SM)
        .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
}

static TRIGGERS: LazyLock<[Style; 2]> = LazyLock::new(|| [trigger_look(false), trigger_look(true)]);
static ITEM: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Position, "relative"));
static LINK: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::MinHeight, 40)
        .with(StyleKey::Padding, 8)
        .with(StyleKey::Radius, tokens::RADIUS_SM)
        .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
});

/// The links' panel, under its trigger's inline start (its right edge right to left).
fn content_look(rtl: bool) -> Style {
    Style::new()
        .with(StyleKey::Position, "absolute")
        .with(StyleKey::Top, "100%")
        .with(if rtl { StyleKey::Right } else { StyleKey::Left }, 0)
        .with(StyleKey::Margin, StyleValue::Sides(Shared::new(Sides { top: Some(6.into()), ..Sides::default() })))
        .with(StyleKey::MinWidth, 240)
        .with(StyleKey::Padding, 6)
        .with(StyleKey::Background, ThemeColor::Card)
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Radius, tokens::RADIUS_MD)
        .with(StyleKey::ZIndex, 1000)
        .with(StyleKey::PointerEvents, "block")
        .with(StyleKey::PositionTryFallbacks, "flip-block, flip-inline, flip-block flip-inline")
}

static CONTENTS: LazyLock<[Style; 2]> = LazyLock::new(|| [content_look(false), content_look(true)]);

fn highlight(on: bool) -> StyleValue {
    if on { StyleValue::from(ThemeColor::Muted) } else { StyleValue::from("#00000000") }
}

/// The app's callbacks, shared by every trigger and link.
struct Changes {
    value: Option<Callback<String>>,
    open: Option<Callback<Option<String>>>,
}

impl Changes {
    fn choose(&self, value: &str) {
        if let Some(on_value_change) = &self.value {
            on_value_change.call(value.to_string());
        }
        self.open(None);
    }

    fn open(&self, value: Option<String>) {
        if let Some(on_open_value_change) = &self.open {
            on_open_value_change.call(value);
        }
    }
}

/// What every item reads.
struct Menu {
    part: Part,
    /// `value` and `openValue`, checked against the items.
    value: Computed<Option<String>>,
    open_value: Computed<Option<String>>,
    rtl: Prop<bool>,
    changes: Rc<Changes>,
}

#[allow(non_snake_case)]
pub fn NavigationMenu(props: NavigationMenuProps) -> Node {
    props.render(|root, state| {
        let NavigationMenuState { items, value, open_value, on_value_change, on_open_value_change } = state;
        let part: Part = Rc::new(part_ids(&root));
        let rtl = memo(root.watched(El::text_direction).map(|direction| crate::state::direction(direction.as_deref()).is_rtl()));
        root.attr(&CONTROL, Prop::Static(AttrValue::shared(ControlProps { orientation: "horizontal".into(), ..ControlProps::new("navigation") })));
        let items = {
            let items = Prop::given_or(items, Vec::new());
            computed(move || checked(items.get()))
        };
        let value = {
            let value = Prop::given(value);
            computed(move || {
                let value = value.get();
                let selectable = items.with(|items| value.as_ref().is_none_or(|value| items.iter().any(|item| item.chooses(value))));
                assert!(selectable, "tarve: NavigationMenu value must reference a selectable item");
                value
            })
        };
        let open_value = {
            let open_value = Prop::given(open_value);
            computed(move || {
                let open = open_value.get();
                let openable = items.with(|items| open.as_ref().is_none_or(|open| items.iter().any(|item| !item.links.is_empty() && item.value == *open)));
                assert!(openable, "tarve: NavigationMenu openValue must reference an item with links");
                open
            })
        };
        let menu = Menu { part, value, open_value, rtl, changes: Rc::new(Changes { value: on_value_change, open: on_open_value_change }) };
        // Each item, kept by value (and by having links) as `items` changes.
        let each = move || items.get().as_ref().clone();
        root.children(keyed_rows(each, |item: &NavigationMenuItem| (item.value.clone(), item.links.is_empty()), NavigationMenuItem::eq, move |item| entry(item, &menu)));
        root.into_node()
    })
}

impl NavigationMenuItem {
    /// Choosing `value` chooses it or one of its links.
    fn chooses(&self, value: &str) -> bool {
        if self.links.is_empty() { self.value == value } else { self.links.iter().any(|link| link.value == value) }
    }
}

/// The items, their values and the values that can be chosen checked to be unique.
fn checked(items: Vec<NavigationMenuItem>) -> Rc<Vec<NavigationMenuItem>> {
    let mut values: Vec<&str> = items.iter().map(|item| item.value.as_str()).collect();
    values.sort_unstable();
    values.dedup();
    assert!(values.len() == items.len(), "tarve: NavigationMenu item values must be unique");
    let mut selectable: Vec<&str> = items
        .iter()
        .flat_map(|item| if item.links.is_empty() { vec![item.value.as_str()] } else { item.links.iter().map(|link| link.value.as_str()).collect() })
        .collect();
    let count = selectable.len();
    selectable.sort_unstable();
    selectable.dedup();
    assert!(selectable.len() == count, "tarve: NavigationMenu selectable values must be unique");
    Rc::new(items)
}

/// An item (`item` holding it as it is now): its trigger, and while it is open its links.
fn entry(item: Signal<NavigationMenuItem>, menu: &Menu) -> Node {
    let (own, direct) = item.with_untracked(|item| (item.value.clone(), item.links.is_empty()));
    let (value, open_value) = (menu.value, menu.open_value);
    let open = {
        let own = own.clone();
        computed(move || open_value.with(|open| open.as_deref() == Some(own.as_str())))
    };
    let current = computed(move || value.with(|value| value.as_ref().is_some_and(|value| item.with(|item| item.chooses(value)))));
    let trigger = {
        let id = own_part(&menu.part, "trigger", &own);
        let changes = menu.changes.clone();
        let own = own.clone();
        let background = Prop::Dynamic(Rc::new(move || highlight(open.get() || current.get())));
        let control = Prop::Dynamic(Rc::new(move || {
            let control = ControlProps { label: item.with(|item| item.label.clone()).into(), ..ControlProps::new("menuitem") };
            AttrValue::shared(if direct { ControlProps { checked: Some(current.get()), ..control } } else { ControlProps { expanded: Some(open.get()), ..control } })
        }));
        let caret = move || if open.get() { "chevron-up" } else { "chevron-down" }.to_string();
        create(Pressable, move |p| {
            let p = match id {
                Some(id) => p.id(id),
                None => p,
            };
            let p = p.disabled(move || item.with(|item| item.disabled));
            p.element().attr(&CONTROL, control);
            p.onClick(move |_| {
                if direct {
                    changes.choose(&own);
                } else {
                    changes.open((!untrack(|| open.get())).then(|| own.clone()));
                }
            })
            .style(TRIGGERS[usize::from(direct)].clone())
            .style_key(StyleKey::Background, background)
            .children(move || {
                let color = move || if item.with(|item| item.disabled) { "var(--disabled-foreground)" } else { "var(--foreground)" }.to_string();
                let text = create(Text, move |p| p.weight(500).color(color).children(move || move || item.with(|item| item.label.clone())));
                let caret = (!direct).then(|| create(Icon, move |p| p.name(caret).size(14).color("var(--muted-foreground)")));
                (text, caret)
            })
        })
    };
    let content = (!direct).then(|| {
        let (id, part, rtl, changes) = (own_part(&menu.part, "content", &own), menu.part.clone(), menu.rtl.clone(), menu.changes.clone());
        move || open.get().then(|| untrack(|| content(id.clone(), item, &part, value, rtl.clone(), changes.clone())))
    });
    create(Column, move |p| p.style(ITEM.clone()).children(move || (trigger, content)))
}

/// The open item's links, in a portal under it, kept by value as they change.
fn content(id: Option<Prop<String>>, item: Signal<NavigationMenuItem>, part: &Part, value: Computed<Option<String>>, rtl: Prop<bool>, changes: Rc<Changes>) -> Node {
    let rows = {
        let (part, changes) = (part.clone(), changes.clone());
        keyed_rows(move || item.with(|item| item.links.clone()), |link: &NavigationMenuLink| link.value.clone(), NavigationMenuLink::eq, move |link| {
            link_row(link, &part, value, changes.clone())
        })
    };
    let close = changes.clone();
    create(Column, move |p| {
        let p = match id {
            Some(id) => p.id(id),
            None => p,
        };
        let p = p.portal(true).dismissOnOutside(true).onOutsideClick(move || close.open(None)).onEscape(move || changes.open(None)).gap(2);
        let p = match rtl {
            Prop::Static(rtl) => p.style(CONTENTS[usize::from(rtl)].clone()),
            Prop::Dynamic(read) => p.style(move || CONTENTS[usize::from(read())].clone()),
        };
        p.children(move || rows)
    })
}

/// A link (`link` holding it as it is now).
fn link_row(link: Signal<NavigationMenuLink>, part: &Part, value: Computed<Option<String>>, changes: Rc<Changes>) -> Node {
    let own = link.with_untracked(|link| link.value.clone());
    let chosen = {
        let own = own.clone();
        computed(move || value.with(|value| value.as_deref() == Some(own.as_str())))
    };
    let id = own_part(part, "link", &own);
    let background = Prop::Dynamic(Rc::new(move || highlight(chosen.get())));
    let control = Prop::Dynamic(Rc::new(move || {
        let label = link.with(|link| link.label.clone());
        AttrValue::shared(ControlProps { label: label.into(), checked: Some(chosen.get()), ..ControlProps::new("menuitem") })
    }));
    create(Pressable, move |p| {
        let p = match id {
            Some(id) => p.id(id),
            None => p,
        };
        let p = p.disabled(move || link.with(|link| link.disabled));
        p.element().attr(&CONTROL, control);
        p.onClick(move |_| changes.choose(&own)).style(LINK.clone()).style_key(StyleKey::Background, background).children(move || {
            move || {
                let NavigationMenuLink { label, description, .. } = link.get();
                untrack(|| {
                    create(Column, move |p| {
                        p.gap(2).children(move || {
                            let title = create(Text, move |p| p.weight(500).children(move || label));
                            let description = description.map(|text| create(Text, move |p| p.size(12).color("var(--muted-foreground)").children(move || text)));
                            (title, description)
                        })
                    })
                })
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{NavigationMenuItem, NavigationMenuLink};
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

    fn control(app: &mut Headless, id: &str) -> tarve_native::host::Control {
        *app.node(id).unwrap().extra().control.clone().unwrap()
    }

    #[test]
    fn items_open_their_links_and_choose() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let heard = events.clone();
        let mut app = Headless::new(
            move || {
                let value = signal("home".to_string());
                let open = signal(None::<String>);
                let (on_value, on_open) = (heard.clone(), heard);
                view! {
                    <NavigationMenu id="nav" value={value} openValue={move || open.get().unwrap_or_else(|| "docs".to_string())}
                        items={[{ value: "home", label: "Home" }, { value: "docs", label: "Docs", links: [{ value: "intro", label: "Introduction", description: "Start" }] }]}
                        onValueChange={move |next: String| { on_value.borrow_mut().push(format!("value:{next}")); value.set(next); }}
                        onOpenValueChange={move |next: Option<String>| { on_open.borrow_mut().push(format!("open:{}", next.clone().unwrap_or_default())); open.set(next); }} />
                }
            },
            None,
        );
        let nav = control(&mut app, "nav");
        assert_eq!((nav.role.as_str(), nav.orientation.as_str()), ("navigation", "horizontal"));
        let home = control(&mut app, "nav-trigger-home");
        assert_eq!((home.role.as_str(), home.checked, home.group.as_str()), ("menuitem", Some(true), "nav"));
        let docs = control(&mut app, "nav-trigger-docs");
        assert_eq!((docs.expanded, docs.checked, docs.group.as_str()), (Some(true), None, "nav"));
        let content = app.node("nav-content-docs").unwrap();
        assert!(content.portal && content.dismiss_on_outside);
        assert_eq!(style(&content, "left"), json!(0));
        assert_eq!(control(&mut app, "nav-link-intro").checked, Some(false));

        click(&mut app, "nav-link-intro");
        assert_eq!(*events.borrow(), ["value:intro", "open:"]);
        assert_eq!(control(&mut app, "nav-trigger-home").checked, Some(false));
        assert_ne!(style(&app.node("nav-trigger-docs").unwrap(), "background"), style(&app.node("nav-trigger-home").unwrap(), "background"));
        assert_eq!(control(&mut app, "nav-link-intro").checked, Some(true));
    }

    fn item(value: &str, links: &[&str]) -> NavigationMenuItem {
        let links = links.iter().map(|link| NavigationMenuLink { value: link.to_string(), label: link.to_string(), ..NavigationMenuLink::default() }).collect();
        NavigationMenuItem { value: value.into(), label: value.into(), links, ..NavigationMenuItem::default() }
    }

    #[test]
    fn items_changed_keep_the_open_items_links_and_every_trigger() {
        let items = signal(vec![item("docs", &["intro", "api"]), item("blog", &[])]);
        let mut app = Headless::new(move || view! { <NavigationMenu id="nm" openValue="docs" items={move || items.get()} /> }, None);
        let keys = || ["nm-link-intro", "nm-link-api", "nm-trigger-docs", "nm-trigger-blog"].map(|id| crate::dom::with(|dom| dom.key_of(id)));
        let before = keys();
        items.update(|items| items[1].label = "News".into());
        app.advance(std::time::Duration::ZERO);
        assert_eq!(keys(), before, "another item's label keeps the open item's links and the triggers");
        assert_eq!(control(&mut app, "nm-trigger-blog").label, "News");
        items.update(|items| items[0].links[0].label = "Start".into());
        app.advance(std::time::Duration::ZERO);
        assert_eq!(keys(), before, "a link's label keeps the links and the triggers");
        assert_eq!(control(&mut app, "nm-link-intro").label, "Start");
    }

    #[test]
    fn a_moved_changed_and_a_returning_item_show_as_fresh_while_open() {
        use super::super::popover::testing::{live, same_as_fresh};
        type Spec = Vec<(&'static str, Vec<&'static str>)>;
        fn items(spec: &Spec) -> Vec<NavigationMenuItem> {
            spec.iter().map(|(value, links)| item(value, links)).collect()
        }
        let view = |spec: Spec| move || view! { <NavigationMenu id="nm" openValue="docs" items={items(&spec)} /> };
        let (app, spec) = live(vec![("home", vec![]), ("docs", vec!["intro", "api"]), ("blog", vec![])], |spec| {
            view! { <NavigationMenu id="nm" openValue="docs" items={move || items(&spec.get())} /> }
        });
        let moved: Spec = vec![("docs", vec!["api", "intro", "faq"]), ("home", vec![]), ("blog", vec![])];
        spec.set(moved.clone());
        same_as_fresh(app, view(moved));
        let (mut app, spec) = live(vec![("home", vec![]), ("docs", vec!["intro", "api"]), ("blog", vec![])], |spec| {
            view! { <NavigationMenu id="nm" openValue="docs" items={move || items(&spec.get())} /> }
        });
        spec.set(vec![("home", vec![]), ("docs", vec!["intro"])]);
        app.advance(std::time::Duration::ZERO);
        let back: Spec = vec![("blog", vec![]), ("docs", vec!["api", "intro"]), ("home", vec![])];
        spec.set(back.clone());
        same_as_fresh(app, view(back));
    }

    #[test]
    fn without_an_id_an_items_trigger_stays_as_another_changes() {
        let items = signal(vec![item("docs", &[]), item("blog", &[])]);
        let mut app = Headless::new(move || view! { <NavigationMenu items={move || items.get()} /> }, None);
        let before = app.id_at(&[0, 0, 0]);
        items.update(|items| items[1].label = "News".into());
        app.advance(std::time::Duration::ZERO);
        assert_eq!(app.id_at(&[0, 0, 0]), before);
    }

    #[test]
    fn escape_and_a_press_outside_close_the_links() {
        let open = Rc::new(RefCell::new(Vec::new()));
        let heard = open.clone();
        let mut app = Headless::new(
            move || {
                let value = signal(Some("docs".to_string()));
                view! {
                    <NavigationMenu id="nav" openValue={move || value.get().unwrap_or_default()}
                        items={[{ value: "docs", label: "Docs", links: [{ value: "intro", label: "Introduction" }] }, { value: "api", label: "API", links: [{ value: "ref", label: "Reference" }] }]}
                        onOpenValueChange={move |next: Option<String>| { heard.borrow_mut().push(next.clone()); if next.is_some() { value.set(next); } }} />
                }
            },
            None,
        );
        app.fire(&[0, 0, 1], "onEscape", &[]).unwrap();
        click(&mut app, "nav-trigger-docs");
        click(&mut app, "nav-trigger-api");
        assert!(app.node("nav-content-docs").is_none());
        assert_eq!(app.node("nav-content-api").unwrap().children.len(), 1);
        assert_eq!(*open.borrow(), [None, None, Some("api".to_string())]);
    }

    #[test]
    fn the_links_follow_the_text_direction() {
        let slot = Rc::new(std::cell::Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let direction = signal("ltr".to_string());
                handle.set(Some(direction));
                view! {
                    <NavigationMenu id="nav" openValue="docs" style={{ textDirection: direction }}
                        items={[{ value: "docs", label: "Docs", links: [{ value: "intro", label: "Introduction" }] }]} />
                }
            },
            None,
        );
        assert_eq!(style(&app.node("nav-content-docs").unwrap(), "left"), json!(0));
        slot.get().unwrap().set("rtl".to_string());
        app.advance(std::time::Duration::ZERO);
        let content = app.node("nav-content-docs").unwrap();
        assert_eq!((style(&content, "right"), style(&content, "left")), (json!(0), Value::Null));
    }

    #[test]
    fn items_follow_their_signal() {
        let slot = Rc::new(RefCell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let more = signal(false);
                *handle.borrow_mut() = Some(more);
                let item = |value: &str| NavigationMenuItem { value: value.into(), label: value.to_uppercase(), ..NavigationMenuItem::default() };
                view! { <NavigationMenu id="nav" value="b" items={move || if more.get() { vec![item("a"), item("b")] } else { vec![item("b")] }} /> }
            },
            None,
        );
        let more = slot.borrow().unwrap();
        more.set(true);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(app.node("nav").unwrap().children.len(), 2);
        super::super::resizable::tests::same_as_fresh(app, &["nav-trigger-a", "nav-trigger-b"], || {
            view! { <NavigationMenu id="nav" value="b" items={[{ value: "a", label: "A" }, { value: "b", label: "B" }]} /> }
        });
    }

    #[test]
    #[should_panic(expected = "NavigationMenu selectable values must be unique")]
    fn a_link_with_an_item_value_is_refused() {
        let _app = Headless::new(
            || view! { <NavigationMenu items={[{ value: "home", label: "Home" }, { value: "docs", label: "Docs", links: [{ value: "home", label: "Duplicate" }] }]} /> },
            None,
        );
    }
}
