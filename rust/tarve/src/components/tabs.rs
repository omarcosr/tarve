//! `<Tabs value items onValueChange>` (packages/core/src/controls.ts): a row of tabs (a tablist whose
//! tabs the arrows move between) over the chosen item's content. A press on a tab asks for its
//! value; the parent holds the value. The element is the column around them.
//! Differs from TSX: a tab's `content` written as markup is built once, where it is written, and kept while another tab shows (TSX mounts it afresh); given as a closure it is built each time its tab is chosen and disposed when another is, as TSX's: `{ value: "a", label: "A", content: move || view! { <Input /> } }`.
use super::virtual_list::{Built, build_first};
use super::{For, Pressable, Row, Text};
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::{self, D_PROPS, Dom, Element, KEPT, Node};
use crate::elements::attrs::DISABLED;
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{Computed, Owner, Signal, batch, computed, effect, on_cleanup, signal, untrack};
use crate::style::{Style, StyleKey, StyleValue, tokens};
use crate::surface::props;
use crate::view::View;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::hash::Hash;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides};

/// What an item shows while it is chosen (a carousel's slide, a sidebar item's badge): its markup,
/// built once and kept while another item shows.
#[derive(Clone, Default)]
pub struct ItemContent(Option<Rc<Node>>);

impl ItemContent {
    /// Its elements.
    pub(crate) fn keys(&self) -> Vec<dom::Key> {
        self.0.as_ref().map(|node| node.keys().to_vec()).unwrap_or_default()
    }
}

impl PartialEq for ItemContent {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
}

impl std::fmt::Debug for ItemContent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ItemContent").field(&self.keys()).finish()
    }
}

/// `content: <Text>"…"</Text>`: any view.
impl<V: View> IntoProp<ItemContent> for V {
    fn into_prop(self) -> ItemContent {
        ItemContent(Some(Rc::new(self.into_node())))
    }
}

/// What a tab's or an accordion item's `content` holds: markup built where it is written
/// (`<Text>"…"</Text>`), or a closure (`move || view! { … }`) the component builds itself when it
/// shows it.
#[derive(Clone, Default)]
pub struct PanelContent(Option<Filler>);

#[derive(Clone)]
enum Filler {
    Built(Rc<Node>),
    Build(Rc<dyn Fn() -> Node>),
}

impl PanelContent {
    fn built(node: Node) -> Self {
        Self(Some(Filler::Built(Rc::new(node))))
    }
}

impl PartialEq for PanelContent {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(Filler::Built(a)), Some(Filler::Built(b))) => Rc::ptr_eq(a, b),
            (Some(Filler::Build(a)), Some(Filler::Build(b))) => Rc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
}

impl std::fmt::Debug for PanelContent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            None => f.write_str("PanelContent(empty)"),
            Some(Filler::Built(node)) => f.debug_tuple("PanelContent").field(&node.keys()).finish(),
            Some(Filler::Build(_)) => f.write_str("PanelContent(closure)"),
        }
    }
}

/// Markup: `<Text>"…"</Text>`.
impl IntoProp<PanelContent> for Node {
    fn into_prop(self) -> PanelContent {
        PanelContent::built(self)
    }
}

/// `move || view! { … }`: built by the component when it shows it.
impl<F: Fn() -> V + 'static, V: View + 'static> IntoProp<PanelContent> for F {
    fn into_prop(self) -> PanelContent {
        PanelContent(Some(Filler::Build(Rc::new(move || self().into_node()))))
    }
}

macro_rules! text_slot {
    ($($type:ty),*) => {$(
        /// Text.
        impl IntoProp<PanelContent> for $type {
            fn into_prop(self) -> PanelContent {
                PanelContent::built(self.into_node())
            }
        }
    )*};
}

text_slot!(&'static str, String, i32, f64);

crate::options! {
    /// One tab of Tabs (`{ value: "a", label: "A", content: <Text>"…"</Text> }`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct TabItem {
        pub value: String,
        pub label: String,
        /// What shows while it is chosen: markup is built once and kept, detached, while another
        /// tab shows; a closure is built each time it is chosen and disposed, its effects, timers
        /// and typed text with it, when another is, as TSX mounts it: `content: move || view! { <Input /> }`.
        pub content: PanelContent,
        pub disabled: bool,
    }
}

/// What a Tabs' builder holds beside its element.
#[derive(Default)]
pub struct TabsState {
    value: Option<Prop<String>>,
    items: Option<Prop<Vec<TabItem>>>,
    on_value_change: Option<Callback<String>>,
}

static LOOK: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Direction, "column").with(StyleKey::Gap, 14));

static TABLIST: LazyLock<Style> =
    LazyLock::new(|| Style::new().with(StyleKey::Padding, 4).with(StyleKey::Background, ThemeColor::Muted).with(StyleKey::Radius, tokens::RADIUS_MD));

fn tab(selected: bool) -> Style {
    let (background, hover): (StyleValue, StyleValue) =
        if selected { (ThemeColor::Card.into(), ThemeColor::Card.into()) } else { ("#00000000".into(), ThemeColor::SecondaryHover.into()) };
    let padding = Sides { left: Some(12.into()), right: Some(12.into()), ..Sides::default() };
    Style::new()
        .with(StyleKey::Height, 32)
        .with(StyleKey::Padding, StyleValue::Sides(Shared::new(padding)))
        .with(StyleKey::Align, "center")
        .with(StyleKey::Justify, "center")
        .with(StyleKey::Background, background)
        .with(StyleKey::Hover, Style::new().with(StyleKey::Background, hover))
}

static SELECTED: LazyLock<Style> = LazyLock::new(|| tab(true));
static IDLE: LazyLock<Style> = LazyLock::new(|| tab(false));

tag!(TabsTag, "Tabs", Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Tabs", "column") }, [OWN], state = TabsState);

pub type TabsProps = ElementProps<TabsTag>;

props! {
    impl ElementProps<TabsTag> => OWN {
        /// The chosen tab's value.
        pub fn value(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        /// The tabs (`[{ value, label, content, disabled }]`).
        {list: TabItem}
        pub fn items(mut self, items: impl IntoProp<Prop<Vec<TabItem>>>) -> Self {
            self.state.items = Some(items.into_prop());
            self
        }

        /// A press on a tab: its value.
        pub fn onValueChange(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_value_change = Some(Callback::new(f));
            self
        }

        /// What it holds is its own: children go nowhere, as in TSX.
        pub fn children<V: View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

/// A region showing the elements `keys` names now: it neither builds nor disposes them, so one
/// hidden is kept as it was.
pub(crate) fn shown(keys: impl Fn() -> Vec<dom::Key> + 'static) -> Node {
    let anchor = Element::fragment(None);
    let anchor_key = anchor.key();
    let region = effect(move || {
        let keys = keys();
        // What leaves stays its holder's, not disposed here.
        dom::with(|dom| dom.replace_children(anchor_key, keys));
    });
    owned_by(&anchor, region);
    anchor.into_node()
}

fn owned_by(anchor: &Element, region: crate::reactive::Effect) {
    let key = anchor.key();
    dom::with(|dom| {
        if let Some(el) = dom.get_mut(key) {
            el.set_owner(Some(region.id()));
        }
    });
}

/// A region showing the slot `slot` gives now (an item's content while it is chosen): markup is
/// attached while shown and kept, detached, while hidden; a closure is built each time it shows
/// and disposed, with what its build made, each time it hides. Markup is its item's: it outlives
/// the region (an Accordion row whose item left, Tabs unmounted) and shows again wherever its
/// item does.
pub(crate) fn showing(slot: impl Fn() -> PanelContent + 'static) -> Node {
    let slot = computed(slot);
    let anchor = Element::fragment(None);
    let anchor_key = anchor.key();
    let mut built: Option<Node> = None;
    let mut held = Held { anchor: anchor_key, markup: None };
    let region = effect(move || {
        let (keys, now, markup) = match slot.get().0 {
            None => (Vec::new(), None, None),
            Some(Filler::Built(node)) => (node.keys().to_vec(), None, Some(node)),
            Some(Filler::Build(build)) => {
                let node = untrack(|| build());
                (node.keys().to_vec(), Some(node), None)
            }
        };
        let before = dom::with(|dom| {
            dom.replace_children(anchor_key, keys);
            held.swap(dom, markup)
        });
        // The closure's last build goes once it is detached; markup stays its item's.
        drop(before);
        drop(std::mem::replace(&mut built, now));
    });
    owned_by(&anchor, region);
    anchor.into_node()
}

/// The markup a `showing` region shows, kept from disposal (`KEPT`): disposing what holds the
/// region passes it by, the region's owner first or its elements first. When the region goes, the
/// markup still in it is let go of; a node of the anchor's taking it natively, the flush gives it
/// one of its own unless a list moves it (`Dom::settle`).
struct Held {
    anchor: dom::Key,
    markup: Option<Rc<Node>>,
}

impl Held {
    /// `markup` (attached already) is shown from now on; gives the markup shown before, let go of
    /// unless another region shows it.
    fn swap(&mut self, dom: &mut Dom, markup: Option<Rc<Node>>) -> Option<Rc<Node>> {
        for &key in self.markup.iter().flat_map(|before| before.keys()) {
            if dom.get(key).is_some_and(|el| el.parent.is_none()) {
                dom.release(key);
            }
        }
        for &key in markup.iter().flat_map(|now| now.keys()) {
            if let Some(el) = dom.get_mut(key) {
                el.flags |= KEPT;
            }
        }
        std::mem::replace(&mut self.markup, markup)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let Some(markup) = self.markup.take() else {
            return;
        };
        let anchor = self.anchor;
        dom::with(|dom| {
            let shown: Vec<dom::Key> = markup.keys().iter().copied().filter(|key| dom.get(*key).is_some_and(|el| el.parent == Some(anchor))).collect();
            dom.replace_children(anchor, Vec::new());
            for key in shown {
                dom.release(key);
                if let Some(el) = dom.get_mut(key) {
                    el.parent = None;
                }
            }
        });
        // Its item may have let go of it already: it goes now, outside the arena's borrow.
        drop(markup);
    }
}

/// A prop of a list, read once per change (each item built once).
pub(crate) fn item_list<T: Clone + PartialEq + 'static>(items: Option<Prop<Vec<T>>>) -> Computed<Rc<Vec<T>>> {
    let items = Prop::given_or(items, Vec::new());
    computed(move || Rc::new(items.get()))
}

#[allow(non_snake_case)]
pub fn Tabs(props: TabsProps) -> Node {
    props.render(|root, state| {
        let TabsState { value, items, on_value_change } = state;
        let value = Prop::given_or(value, String::new());
        let items = item_list(items);
        let tabs = tab_list(items, value.clone(), on_value_change);
        let list = create(Row, move |p| p.gap(4).control(ControlProps::new("tablist")).style(TABLIST.clone()).children(move || tabs));
        let content = showing(move || {
            let value = value.get();
            items.with(|items| items.iter().find(|item| item.value == value).map(|item| item.content.clone()).unwrap_or_default())
        });
        root.children((list, content));
        root.into_node()
    })
}

/// Each item's place in `items` by its value (a repeated value's first), made once per change.
pub(crate) fn places<T: 'static>(items: Computed<Rc<Vec<T>>>, value: fn(&T) -> &str) -> Computed<Rc<FxHashMap<String, usize>>> {
    computed(move || {
        items.with(|items| {
            let mut places = FxHashMap::default();
            for (at, item) in items.iter().enumerate() {
                places.entry(value(item).to_string()).or_insert(at);
            }
            Rc::new(places)
        })
    })
}

/// An item's key in its list: its value, and which copy of that value it is (TSX tells items of
/// one value apart by their order, each showing its own).
pub(crate) type ItemKey = (String, usize);

/// The keys of `items`, in order.
pub(crate) fn item_keys<T>(items: &[T], value: fn(&T) -> &str) -> Vec<ItemKey> {
    let mut copies: FxHashMap<&str, usize> = FxHashMap::default();
    items
        .iter()
        .map(|item| {
            let value = value(item);
            let copy = copies.entry(value).or_default();
            *copy += 1;
            (value.to_string(), *copy - 1)
        })
        .collect()
}

/// A list's items, their keys and where each key is: made once per change, for each kept row to
/// find its item by its key.
pub(crate) struct Lookup<T> {
    pub(crate) items: Rc<Vec<T>>,
    pub(crate) keys: Vec<ItemKey>,
    at: FxHashMap<ItemKey, usize>,
}

/// A new list is a change.
impl<T> PartialEq for Lookup<T> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.items, &other.items)
    }
}

impl<T> Lookup<T> {
    /// The item whose key is `key`.
    pub(crate) fn get(&self, key: &ItemKey) -> Option<&T> {
        self.at.get(key).map(|&index| &self.items[index])
    }
}

/// `items` with the lookup of their keys.
pub(crate) fn lookup<T: 'static>(items: Computed<Rc<Vec<T>>>, value: fn(&T) -> &str) -> Computed<Rc<Lookup<T>>> {
    computed(move || {
        let items = items.get();
        let keys = item_keys(&items, value);
        let at = keys.iter().cloned().enumerate().map(|(index, key)| (key, index)).collect();
        Rc::new(Lookup { items, keys, at })
    })
}

/// The item whose key is `own`, as it is now (a kept row reads its item again when the list
/// changes).
pub(crate) fn item_of<T: Clone + PartialEq + 'static>(lookup: Computed<Rc<Lookup<T>>>, own: ItemKey) -> Computed<Option<T>> {
    computed(move || lookup.with(|lookup| lookup.get(&own).cloned()))
}

/// A `<For>` of `items` keyed by `key` whose rows stay as their items change: each row holds its
/// item in a signal of its own, which the list sets only for an item that changed (`same` says
/// it did not). A row reads its item there (`row`); new keys build a row, gone ones go.
pub(crate) fn keyed_rows<T: Clone + 'static, K: Eq + Hash + Clone + 'static>(
    items: impl Fn() -> Vec<T> + 'static,
    key: fn(&T) -> K,
    same: fn(&T, &T) -> bool,
    row: impl Fn(Signal<T>) -> Node + 'static,
) -> Node {
    let rows: Rc<RefCell<FxHashMap<K, Signal<T>>>> = Rc::default();
    let each = {
        let rows = rows.clone();
        move || {
            let items = items();
            untrack(|| {
                let changed: Vec<(Signal<T>, T)> = {
                    let rows = rows.borrow();
                    items
                        .iter()
                        .filter_map(|item| rows.get(&key(item)).filter(|row| !row.with_untracked(|was| same(was, item))).map(|row| (*row, item.clone())))
                        .collect()
                };
                batch(|| {
                    for (row, item) in changed {
                        row.update(|was| *was = item);
                    }
                });
            });
            items
        }
    };
    create(For, move |p| {
        p.each(each).key(key).kept_children(move |item: T| {
            let own = key(&item);
            let item = signal(item);
            rows.borrow_mut().insert(own.clone(), item);
            let rows = rows.clone();
            on_cleanup(move || {
                let mut rows = rows.borrow_mut();
                if rows.get(&own) == Some(&item) {
                    rows.remove(&own);
                }
            });
            row(item)
        })
    })
}

/// What a tab shows: its label, whether it is disabled, whether it is chosen.
type TabShown = (String, bool, bool);

/// The tabs: `<For>` keeps a tab by its key, and the list brings a kept tab up to date as its
/// label, its being disabled or its being chosen changes: a tab holds no computed, effect or region
/// of its own.
fn tab_list(items: Computed<Rc<Vec<TabItem>>>, value: Prop<String>, on_value_change: Option<Callback<String>>) -> Node {
    let built: Built<ItemKey, TabShown> = Built::default();
    // Its label built again keeps its node: a label changed sets the text of the same one.
    let update = {
        let built = built.clone();
        move |key: &ItemKey, owner: Owner, element: dom::Key, (label, disabled, selected): &TabShown, content: bool| {
            let (label, disabled, selected) = (label.clone(), *disabled, *selected);
            dom::wrote(element, |dom| {
                dom.set_attr(element, &DISABLED, disabled.into(), D_PROPS);
                dom.set_attr(element, &CONTROL, AttrValue::shared(ControlProps::new("tab").label(label.clone()).selected(selected)), D_PROPS);
                dom.replace_style(element, if selected { SELECTED.clone() } else { IDLE.clone() });
            });
            if content {
                built.again(key, owner, &[element], move || vec![tab_text(label, disabled)]);
            }
        }
    };
    // The tabs whose being chosen changed show it: every copy of the value that was chosen and of
    // the one chosen now.
    {
        let (built, value, update) = (built.clone(), value.clone(), update.clone());
        let mut before: Option<String> = None;
        effect(move || {
            let now = value.get();
            untrack(|| {
                for changed in [before.take(), Some(now.clone())].into_iter().flatten() {
                    let selected = changed == now;
                    let mut key = (changed, 0);
                    while built.with(&key, |_| ()).is_some() {
                        for (owner, element, _, next) in built.moved_every(&key, |(label, disabled, was)| (*was != selected).then(|| (label.clone(), *disabled, selected))) {
                            update(&key, owner, element, &next, false);
                        }
                        key.1 += 1;
                    }
                }
            });
            before = Some(now);
        });
    }
    let each = {
        let built = built.clone();
        move || {
            let items = items.get();
            let keys = item_keys(&items, |item: &TabItem| item.value.as_str());
            untrack(|| {
                built.begin();
                for (item, key) in items.iter().zip(&keys) {
                    let mut fresh = None;
                    let moved = built.moved(key, |(label, disabled, selected)| {
                        (*label != item.label || *disabled != item.disabled).then(|| {
                            let next = (item.label.clone(), item.disabled, *selected);
                            fresh = Some(next.clone());
                            next
                        })
                    });
                    if let (Some((owner, element, _)), Some(next)) = (moved, fresh) {
                        update(key, owner, element, &next, true);
                    }
                }
                built.end();
            });
            items.iter().zip(keys).map(|(item, key)| (key, item.label.clone(), item.disabled)).collect::<Vec<_>>()
        }
    };
    create(For, move |p| {
        p.each(each).key(|(key, _, _): &(ItemKey, String, bool)| key.clone()).kept_children(move |(key, label, disabled)| {
            let owner = Owner::current().expect("a row of <For> has an owner");
            let own = key.0.clone();
            let selected = untrack(|| value.get()) == own;
            let control = ControlProps::new("tab").label(label.clone()).selected(selected);
            let (content, record) = build_first(owner, || tab_text(label.clone(), disabled));
            let on_click = {
                let (on_value_change, own) = (on_value_change.clone(), own.clone());
                move |_| {
                    if let Some(on_value_change) = &on_value_change {
                        on_value_change.call(own.clone());
                    }
                }
            };
            let look = if selected { SELECTED.clone() } else { IDLE.clone() };
            let node = create(Pressable, move |p| p.disabled(disabled).control(control).onClick(on_click).style(look).children(move || content));
            built.built_kept(key, owner, node.keys()[0], (label, disabled, selected), record);
            node
        })
    })
}

/// A tab's label, inked as its being disabled says.
fn tab_text(label: String, disabled: bool) -> Node {
    let ink = if disabled { "var(--disabled-foreground)" } else { "var(--foreground)" };
    create(Text, move |p| p.size(13).weight(500).color(ink).children(move || label))
}

#[cfg(test)]
mod tests {
    use super::super::checkbox::tests::{find, follows};
    use super::TabItem;
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::cell::Cell;
    use std::rc::Rc;
    use tarve_native::host::{Click, Event};

    fn item(value: &str) -> TabItem {
        // Content made inside the app it shows in.
        let text = value.to_string();
        TabItem::default().value(value).label(value.to_uppercase()).content(move || text.clone())
    }

    #[test]
    fn value_and_items_follow_their_props() {
        let items = || vec![item("a"), item("b")];
        follows(String::from("a"), String::from("b"), move |value: Prop<String>| view! { <Tabs value={value} items={items()} /> });
        let changed = [vec![item("a"), item("b").label("Bee")], vec![item("a"), item("b").disabled(true)], vec![item("b"), item("c")]];
        for next in changed {
            follows(items(), next, |items: Prop<Vec<TabItem>>| view! { <Tabs value="b" items={items} /> });
        }
    }

    #[test]
    fn a_label_changed_under_its_value_keeps_its_nodes() {
        use super::super::popover::testing::relabel;
        let items = |label: &'static str| vec![TabItem::default().value("a").label(label), TabItem::default().value("b").label("Beta")];
        relabel("Alpha", "Alpha 2", ("Alpha", "Alpha 2"), move |label: Prop<&'static str>| view! { <Tabs value="a" items={move || items(label.get())} /> });
    }

    #[test]
    fn a_closure_content_is_built_when_chosen_and_disposed_when_not_markup_kept() {
        let (builds, disposals) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (built, disposed) = (builds.clone(), disposals.clone());
        let mut app = Headless::new(
            move || {
                let tab = signal(String::from("lazy"));
                let lazy = move || {
                    built.set(built.get() + 1);
                    let disposed = disposed.clone();
                    on_cleanup(move || disposed.set(disposed.get() + 1));
                    view! { <Text id="lazy">"lazy"</Text> }
                };
                view! {
                    <Tabs id="tabs" value={move || tab.get()} onValueChange={move |next| tab.set(next)}
                        items={[{ value: "lazy", label: "Lazy", content: lazy }, { value: "kept", label: "Kept", content: <Text id="kept">"kept"</Text> }]} />
                }
            },
            None,
        );
        let tab = |app: &mut Headless, index: usize| app.id_at(&[0, 0, index]).unwrap();
        assert!(find(&app.document()["root"], "lazy").is_some());
        assert_eq!((builds.get(), disposals.get()), (1, 0));
        let kept = tab(&mut app, 1);
        app.send(Event::Click(Click::of(kept)), false);
        let document = app.document();
        assert!(find(&document["root"], "lazy").is_none());
        assert!(find(&document["root"], "kept").is_some());
        assert_eq!((builds.get(), disposals.get()), (1, 1), "hidden, the closure's build is disposed");
        let lazy = tab(&mut app, 0);
        app.send(Event::Click(Click::of(lazy)), false);
        assert!(find(&app.document()["root"], "lazy").is_some());
        assert_eq!((builds.get(), disposals.get()), (2, 1), "shown again, built again");
    }

    /// TSX keeps tabs of one value apart by their order: each shows its own label, both are chosen
    /// while the value is theirs, the first one's content shows, and a change reaches its copy.
    #[test]
    fn tabs_of_one_value_show_their_own() {
        let value = signal(String::from("a"));
        let slot = Rc::new(Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let items = signal(vec![TabItem::default().value("a").label("One").content("first"), TabItem::default().value("a").label("Two").content("second"), item("b")]);
                handle.set(Some(items));
                view! { <Tabs id="tabs" value={value} items={items} /> }
            },
            None,
        );
        let items = slot.get().unwrap();
        let tabs = |app: &mut Headless| {
            let tabs = find(&app.document()["root"], "tabs").unwrap().clone();
            let shown = tabs["children"][0]["children"].as_array().unwrap().iter().map(|tab| (tab["control"]["label"].as_str().unwrap().to_string(), tab["control"]["selected"] == true)).collect::<Vec<_>>();
            (shown, tabs["children"][1]["text"].clone())
        };
        let pair = |label: &str, selected: bool| (label.to_string(), selected);
        assert_eq!(tabs(&mut app), (vec![pair("One", true), pair("Two", true), pair("B", false)], "first".into()));
        items.update(|items| items[1].label = "Deux".into());
        app.advance(std::time::Duration::ZERO);
        value.set(String::from("b"));
        app.advance(std::time::Duration::ZERO);
        assert_eq!(tabs(&mut app), (vec![pair("One", false), pair("Deux", false), pair("B", true)], "b".into()));
        value.set(String::from("a"));
        app.advance(std::time::Duration::ZERO);
        assert_eq!(tabs(&mut app).0, [pair("One", true), pair("Deux", true), pair("B", false)]);
    }

    /// Tabs unmounted (by a `Show`: its owner goes before its elements; by a `For` row; by a keyed
    /// region: its elements first) and mounted again over the same items show the chosen markup.
    #[test]
    fn markup_content_outlives_the_tabs_showing_it() {
        let slot = Rc::new(Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let on = signal(true);
                handle.set(Some(on));
                let items = |a: Node, b: Node| vec![TabItem::default().value("a").label("A").content(a), TabItem::default().value("b").label("B").content(b)];
                let first = items(view! { <Text id="one">"1"</Text> }, view! { <Text>"-"</Text> });
                let second = items(view! { <Text>"-"</Text> }, "two".into_node());
                let third = items(view! { <Text id="three">"3"</Text> }, view! { <Text>"-"</Text> });
                view! {
                    <Column>
                        <Show when={move || on.get()}><Tabs value="a" items={first.clone()} /></Show>
                        <For each={move || if on.get() { vec![1] } else { Vec::new() }} key={|row: &i32| *row}>{move |_: i32| view! { <Tabs value="b" items={second.clone()} /> }}</For>
                        {move || on.get().then(|| view! { <Tabs key="t" value="a" items={third.clone()} /> })}
                    </Column>
                }
            },
            None,
        );
        let on = slot.get().unwrap();
        let shown = |app: &mut Headless| {
            let document = app.document();
            ["one", "three"].map(|id| find(&document["root"], id).is_some()).into_iter().chain([document.to_string().contains("\"two\"")]).collect::<Vec<_>>()
        };
        assert_eq!(shown(&mut app), [true, true, true]);
        for _ in 0..2 {
            on.set(false);
            app.advance(std::time::Duration::ZERO);
            assert_eq!(shown(&mut app), [false, false, false]);
            on.set(true);
            app.advance(std::time::Duration::ZERO);
            assert_eq!(shown(&mut app), [true, true, true], "the markup shows again");
        }
    }

    /// A closure content starts afresh each time its tab is chosen, as TSX mounts it: typed text is
    /// gone, and what it ran stopped while another tab showed.
    #[test]
    fn a_closure_content_starts_afresh_each_time_its_tab_is_chosen() {
        use crate::components::modal::tests::{counted, starts_afresh};
        starts_afresh(|open, counts| {
            view! { <Tabs value={move || if open.get() { "a" } else { "b" }.to_string()} items={[{ value: "a", label: "A", content: move || counted(counts.clone()) }, { value: "b", label: "B", content: "b" }]} /> }
        });
    }

    /// Whether what `app` sent since the last call made node `id` (else it moved, or stayed).
    fn creates(app: &mut Headless, id: &str) -> bool {
        use tarve_native::host::{Command, Node as NativeNode, TreeMutation};
        fn holds(node: &NativeNode, id: &str) -> bool {
            node.id == id || node.children.iter().any(|child| holds(child, id))
        }
        app.commands().iter().any(|command| match command {
            Command::Mutate { mutations } => mutations.iter().any(|mutation| matches!(mutation, TreeMutation::Create { node } if holds(node, id))),
            Command::Update { root } => holds(root, id),
            _ => false,
        })
    }

    /// Three tab lists over item lists of their own, and `x`, an item whose content is markup
    /// (`m`), in the first.
    fn three_lists() -> (Headless, [Signal<Vec<TabItem>>; 3], TabItem) {
        let slot = Rc::new(std::cell::RefCell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let x = TabItem::default().value("x").label("X").content(view! { <Text id="m">"moving"</Text> });
                let lists = [signal(vec![x.clone()]), signal(Vec::new()), signal(Vec::new())];
                *handle.borrow_mut() = Some((lists, x));
                let [a, b, c] = lists;
                view! { <Column><Tabs id="t0" value="x" items={a} /><Tabs id="t1" value="x" items={b} /><Tabs id="t2" value="x" items={c} /></Column> }
            },
            None,
        );
        app.commands();
        let (lists, x) = slot.borrow_mut().take().unwrap();
        (app, lists, x)
    }

    /// Which of `three_lists` shows the markup.
    fn holder(app: &mut Headless) -> [bool; 3] {
        let document = app.document();
        ["t0", "t1", "t2"].map(|id| find(&document["root"], id).is_some_and(|tabs| find(tabs, "m").is_some()))
    }

    /// An item leaving one tab list for another in one batch: its markup moves, made again nowhere
    /// (the list it left stays).
    #[test]
    fn markup_moves_with_its_item_within_a_batch() {
        let (mut app, [a, b, _], x) = three_lists();
        assert_eq!(holder(&mut app), [true, false, false]);
        for _ in 0..2 {
            a.set(Vec::new());
            b.set(vec![x.clone()]);
            app.advance(std::time::Duration::ZERO);
            assert!(!creates(&mut app, "m"), "moved, not made again");
            assert_eq!(holder(&mut app), [false, true, false]);
            b.set(Vec::new());
            a.set(vec![x.clone()]);
            app.advance(std::time::Duration::ZERO);
            assert!(!creates(&mut app, "m"), "moved back");
            assert_eq!(holder(&mut app), [true, false, false]);
        }
    }

    /// Moved twice before the flush: native sees one move, from where it was to where it is.
    #[test]
    fn markup_moves_twice_in_one_batch() {
        let (mut app, [a, b, c], x) = three_lists();
        a.set(Vec::new());
        b.set(vec![x.clone()]);
        b.set(Vec::new());
        c.set(vec![x.clone()]);
        app.advance(std::time::Duration::ZERO);
        assert!(!creates(&mut app, "m"), "moved, not made again");
        assert_eq!(holder(&mut app), [false, false, true]);
    }

    /// The markup a tab list shows, kept while the node it lies in is replaced (a region builds the
    /// list again in another kind of box): it moves out of the removed node into the new one.
    #[test]
    fn markup_kept_while_its_parent_is_replaced_moves_into_the_new_one() {
        let slot = Rc::new(Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let flip = signal(false);
                handle.set(Some(flip));
                let items = vec![TabItem::default().value("x").label("X").content(view! { <Text id="m">"kept"</Text> })];
                view! {
                    <Column>
                        {move || {
                            let items = items.clone();
                            if flip.get() { view! { <Row id="row"><Tabs value="x" items={items.clone()} /></Row> } } else { view! { <Column id="col"><Tabs value="x" items={items.clone()} /></Column> } }
                        }}
                    </Column>
                }
            },
            None,
        );
        let flip = slot.get().unwrap();
        app.commands();
        for (now, box_id) in [(true, "row"), (false, "col"), (true, "row")] {
            flip.set(now);
            app.advance(std::time::Duration::ZERO);
            assert!(!creates(&mut app, "m"), "moved into the new box, not made again");
            let document = app.document();
            assert!(find(&document["root"], box_id).is_some_and(|node| find(node, "m").is_some()), "in {box_id}");
        }
    }

    #[test]
    fn an_arrow_chooses_the_next_tab_through_the_click_native_sends() {
        let mut app = Headless::new(
            || {
                let tab = signal(String::from("one"));
                view! { <Tabs id="tabs" value={move || tab.get()} onValueChange={move |next| tab.set(next)} items={[{ value: "one", label: "One", content: "first" }, { value: "two", label: "Two", content: "second" }]} /> }
            },
            None,
        );
        // Native moves the focus along the tablist and clicks the tab it reaches.
        let next = app.id_at(&[0, 0, 1]).unwrap();
        app.send(Event::Click(Click::of(next)), false);
        let document = app.document();
        let tabs = find(&document["root"], "tabs").unwrap();
        assert_eq!(tabs["children"][0]["children"][1]["control"]["selected"], true);
        assert_eq!(tabs["children"][1]["text"], "second");
    }

    #[test]
    fn a_press_asks_for_its_tab_and_the_chosen_content_shows() {
        let mut app = Headless::new(
            || {
                let tab = signal(String::from("one"));
                view! {
                    <Tabs id="tabs" value={move || tab.get()} onValueChange={move |next| tab.set(next)}
                        items={[{ value: "one", label: "One", content: <Text id="first">"first"</Text> }, { value: "two", label: "Two", content: <Text id="second">"second"</Text> }, { value: "three", label: "Three", content: <Text>"third"</Text>, disabled: true }]} />
                }
            },
            None,
        );
        let tabs = |app: &mut Headless| find(&app.document()["root"], "tabs").unwrap().clone();
        let first = tabs(&mut app);
        assert_eq!(first["children"][0]["control"]["role"], "tablist");
        assert_eq!(first["children"][0]["children"][0]["control"]["selected"], true);
        assert_eq!(first["children"][1]["id"], "first");
        assert_eq!(first["children"][0]["children"][2]["disabled"], true);
        app.fire(&[0, 0, 1], "onClick", &[]).unwrap();
        let second = tabs(&mut app);
        assert_eq!(second["children"][0]["children"][1]["control"]["selected"], true);
        assert_eq!(second["children"][0]["children"][0]["control"]["selected"], false);
        assert_eq!(second["children"][1]["id"], "second");
        assert_eq!(second["children"].as_array().unwrap().len(), 2);
        app.fire(&[0, 0, 0], "onClick", &[]).unwrap();
        assert_eq!(tabs(&mut app)["children"][1]["id"], "first", "a content shown again is the one built");
    }
}
