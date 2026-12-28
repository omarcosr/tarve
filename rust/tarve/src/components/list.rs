//! `<List items renderItem keyForItem gap ...>` (packages/core/src/list.ts): a Scroll of every
//! item, each mounted and of any height, in a column `gap` apart; without `items`, its children.
//! The element is the Scroll: every other prop is the Scroll's.
//!
//! A row is kept by its key (`keyForItem`, else its index) while `items` changes: a new key builds
//! a row, a key gone takes its row away, and a kept row keeps its element, its content rendered
//! again when its item changed, or its index for a render that reads it (`renderItem={|item,
//! index| …}`, not `renderItem={|item| …}` or `{|item, _| …}`). TSX's re-render calls
//! `renderItem` for every item, an unchanged one rendering the same. The list renders a row again
//! itself (a row holds no signal, effect or region of its own), its elements taking over the
//! native nodes of the last render's: focus and caret stay, its components keep their signals.
//! Differs from TSX: `keyForItem` takes the item by reference (`&T`), where TSX passes the item.
use super::collection_selection::{Collection, IntoCollection, Read};
use super::{Column, For, Show};
use super::scroll::{LOOK, ScrollLike};
use super::virtual_list::{Built, ItemRender, ListClone, ListEq, ListKey, RefFn, build_first};
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::{ElementProps, Tag};
use crate::props::{IntoProp, Prop, create};
use crate::reactive::{Owner, untrack};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::{TagInfo, props};
use crate::view::View;
use std::marker::PhantomData;
use std::rc::Rc;

/// What a List's builder holds beside its element.
#[doc(hidden)]
pub struct PlainListState<T: 'static> {
    items: Option<Collection<T>>,
    render_item: Option<ItemRender<T>>,
    key_for_item: Option<RefFn<T, ListKey>>,
    gap: Option<Prop<f64>>,
    children: Option<Node>,
}

impl<T> Default for PlainListState<T> {
    fn default() -> Self {
        Self { items: None, render_item: None, key_for_item: None, gap: None, children: None }
    }
}

/// The tag of a List of `T`s.
#[doc(hidden)]
pub struct ListTag<T>(PhantomData<fn() -> T>);

static KIND: Kind = Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("List", "scroll") };

impl<T: 'static> Tag for ListTag<T> {
    type State = PlainListState<T>;

    fn kind() -> &'static Kind {
        &KIND
    }

    const INFO: &'static TagInfo = &TagInfo {
        name: "List",
        props: &[
            ElementProps::<Self>::COMMON,
            ElementProps::<Self>::BASE,
            ElementProps::<Self>::ARIA,
            ElementProps::<Self>::OWN,
            ElementProps::<Self>::LIST,
        ],
    };
}

impl<T: 'static> ScrollLike for ListTag<T> {}

pub type ListProps<T> = ElementProps<ListTag<T>>;

props! {
    impl ElementProps<ListTag<T>> where [T: ::core::any::Any] => LIST {
        /// The items, of a type that derives `Clone` and `PartialEq`: a list, a signal or computed
        /// holding one (read in place), or a closure giving one. As `items` changes, a row kept by
        /// its key renders again only when its item changed, or its index for a render that reads
        /// it.
        pub fn items<M>(mut self, items: impl IntoCollection<T, M>) -> Self {
            self.state.items = Some(items.into_collection());
            self
        }

        /// The row of an item (with `items`), of its item and index; `renderItem={|item| …}` or
        /// `{|item, _| …}`, of its item alone, is not rendered again when its row only moves.
        pub fn renderItem<V: View>(mut self, render: impl Fn(T, usize) -> V + 'static) -> Self {
            self.state.render_item = Some(ItemRender::of_index(render));
            self
        }

        /// An item's key: its row is kept by it (by its index without).
        pub fn keyForItem<K: Into<ListKey>>(mut self, key: impl Fn(&T, usize) -> K + 'static) -> Self {
            self.state.key_for_item = Some(Rc::new(move |item: &T, index| key(item, index).into()));
            self
        }

        /// The space between rows (0).
        pub fn gap(mut self, gap: impl IntoProp<Prop<f64>>) -> Self {
            self.state.gap = Some(gap.into_prop());
            self
        }

        /// A length, or `{ top, right, bottom, left }` sides.
        {object: super::layout::SidesOptions}
        pub fn padding(self, padding: impl IntoProp<Prop<StyleValue>>) -> Self {
            self.style_key(StyleKey::Padding, padding.into_prop())
        }

        /// CSS `flex`: `1` is `1 1 0`; a string takes any CSS value.
        pub fn flex(self, flex: impl IntoProp<Prop<StyleValue>>) -> Self {
            self.style_key(StyleKey::Flex, flex.into_prop())
        }

        ["start", "center", "end", "stretch", "baseline", "flex-start", "flex-end"]
        pub fn align(self, align: impl IntoProp<Prop<String>>) -> Self {
            self.style_key(StyleKey::Align, align.into_prop())
        }

        ["start", "center", "end", "between", "around", "evenly", "stretch", "space-between", "space-around", "space-evenly", "flex-start", "flex-end"]
        pub fn justify(self, justify: impl IntoProp<Prop<String>>) -> Self {
            self.style_key(StyleKey::Justify, justify.into_prop().map(|justify| crate::style::alias::short_edge(&justify).map_or(justify, str::to_string)))
        }

        /// What the column shows without `items`.
        pub fn children<V: View>(mut self, children: impl FnOnce() -> V) -> Self {
            if !self.is_kept() {
                self.state.children = Some(untrack(|| children().into_node()));
            }
            self
        }
    }
}

#[allow(non_snake_case)]
impl<T: 'static> ElementProps<ListTag<T>> {
    /// `renderItem` of the item alone, what `view!` calls for `renderItem={|item| …}`: a row that
    /// only moves is not rendered again.
    pub fn renderItemAlone<V: View>(mut self, render: impl Fn(T) -> V + 'static) -> Self {
        self.state.render_item = Some(ItemRender::of_item(render));
        self
    }

    /// `renderItem={|item, _| …}`, what `view!` calls for a closure whose index is `_`: unread,
    /// so a row of its item alone (`renderItemAlone`).
    pub fn renderItemUnread<V: View>(self, render: impl Fn(T, usize) -> V + 'static) -> Self {
        self.renderItemAlone(move |item| render(item, 0))
    }
}

/// What a row is kept by (`key_hash`).
type RowKey = (u8, u64, Option<Rc<str>>);

/// What a row is kept by: its key, "5" and 5 apart, 0 and -0 the same (as TSX's keys are strings).
fn key_hash(key: &ListKey) -> RowKey {
    match key {
        ListKey::Number(number) => (0, if *number == 0.0 { 0 } else { number.to_bits() }, None),
        ListKey::Text(text) => (1, 0, Some(text.as_str().into())),
    }
}

#[allow(non_snake_case)]
pub fn List<T: ListClone + ListEq + 'static>(props: ListProps<T>) -> Node {
    props.render(|root, state| {
        let PlainListState { items, render_item, key_for_item, gap, children } = state;
        let content: Node = match items {
            Some(items) => {
                let ItemRender { render, by_index } = render_item.unwrap_or_else(|| panic!("tarve: List with items requires renderItem"));
                let row_style = Style::new().with(StyleKey::Width, "100%").with(StyleKey::Shrink, 0);
                let given = items.clone();
                let rows = move || {
                    // Each row with the item it shows (and its index, for a render that reads it).
                    let built: Built<RowKey, (T, Option<usize>)> = Built::default();
                    // Each item with its key and index: `For` keeps a row by its key, and a kept row
                    // whose item (or index) changed is rendered again here, once the items are read.
                    // An item read borrowed (a signal's) is cloned only for a row built or changed.
                    let each = {
                        let (items, key_for_item, render, built) = (items.clone(), key_for_item.clone(), render.clone(), built.clone());
                        move || {
                            built.begin();
                            let mut again = Vec::new();
                            let mut row = |index: usize, item: &T| {
                                let key = match &key_for_item {
                                    Some(key) => key(item, index),
                                    None => ListKey::from(index),
                                };
                                let hash = key_hash(&key);
                                let at = by_index.then_some(index);
                                if let Some((owner, element, _)) = built.moved(&hash, |(was, was_at)| (*was != *item || *was_at != at).then(|| (item.clone(), at))) {
                                    again.push((hash.clone(), owner, element, item.clone(), index));
                                }
                                hash
                            };
                            let rows = items.read(|items| match items {
                                Read::Owned(items) => items.into_iter().enumerate().map(|(index, item)| (row(index, &item), Some(item), index)).collect::<Vec<_>>(),
                                Read::Fixed(items) | Read::Held(items) => items
                                    .iter()
                                    .enumerate()
                                    .map(|(index, item)| {
                                        let hash = row(index, item);
                                        let item = (!built.holds(&hash)).then(|| item.clone());
                                        (hash, item, index)
                                    })
                                    .collect(),
                            });
                            for (hash, owner, element, item, index) in again {
                                let render = render.clone();
                                built.again(&hash, owner, &[element], move || vec![render(item, index)]);
                            }
                            built.end();
                            rows
                        }
                    };
                    let (render, style, items) = (render.clone(), row_style.clone(), items.clone());
                    create(For, move |p| {
                        p.each(each).key(|(hash, _, _): &(RowKey, Option<T>, usize)| hash.clone()).kept_children(move |(hash, item, index)| {
                            let item = item.unwrap_or_else(|| untrack(|| items.with(|items| items[index].clone())));
                            let owner = Owner::current().expect("a row of <For> has an owner");
                            let shown = (item.clone(), by_index.then_some(index));
                            let (content, record) = build_first(owner, || render(item, index));
                            let row = crate::__tarve_create!(Column, |p| p.style(style.clone()).children(move || content));
                            built.built_kept(hash, owner, row.keys()[0], shown, record);
                            row
                        })
                    })
                };
                match children {
                    Some(children) if given.is_dynamic() => create(Show, move |p| p.when(move || given.given()).fallback(children).children(rows)),
                    _ => rows(),
                }
            }
            None => children.unwrap_or_default(),
        };
        let gap = Prop::given_or(gap, 0.0);
        root.children(crate::__tarve_create!(Column, move |p| p.gap(gap).style(Style::new().with(StyleKey::Width, "100%")).children(move || content)));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::Value;
    use tarve_style::StyleValue;

    fn texts(node: &Value, out: &mut Vec<String>) {
        if let Some(text) = node["text"].as_str().filter(|text| !text.is_empty()) {
            out.push(text.to_string());
        }
        for child in node["children"].as_array().into_iter().flatten() {
            texts(child, out);
        }
    }

    #[test]
    fn rows_follow_the_items_and_keep_their_nodes_by_key() {
        let items = signal(vec!["a".to_string(), "b".to_string()]);
        let mut app = Headless::new(
            move || view! { <List id="list" gap={4} items={items} keyForItem={|item: &String, _| item.clone()} renderItem={|item: String, _| view! { <Text>{item}</Text> }} /> },
            None,
        );
        let document = app.document();
        let list = &document["root"]["children"][0];
        assert_eq!(list["kind"], "scroll");
        let column = &list["children"][0];
        assert_eq!(column["style"]["gap"], 4);
        let first = column["children"][0]["id"].clone();
        let mut shown = Vec::new();
        texts(list, &mut shown);
        assert_eq!(shown, ["a", "b"]);

        items.set(vec!["c".to_string(), "a".to_string()]);
        app.advance(std::time::Duration::ZERO);
        let document = app.document();
        let column = &document["root"]["children"][0]["children"][0];
        let mut shown = Vec::new();
        texts(column, &mut shown);
        assert_eq!(shown, ["c", "a"]);
        assert_eq!(column["children"][1]["id"], first, "the row of \"a\" is the one built first");
    }

    /// A change of `items` builds a row for a new key alone, takes away only the rows of keys gone,
    /// and renders a kept row's content again only when its item changed, or its index for a render
    /// that reads it (`renderItem={|item, index| …}`, not `renderItem={|item| …}`); every kept
    /// row keeps its element, and the rows show what a fresh mount of the new items shows.
    #[test]
    fn a_change_builds_and_renders_only_the_rows_it_changes() {
        use std::cell::Cell;
        use std::collections::HashSet;
        use std::rc::Rc;
        type Item = (u32, String);
        const N: u32 = 1000;
        let list = |items: Signal<Vec<Item>>, rendered: Rc<Cell<usize>>, by_index: bool| {
            move || {
                let rendered = rendered.clone();
                let key = |item: &Item, _| f64::from(item.0);
                if by_index {
                    let render = move |item: Item, _: usize| {
                        rendered.set(rendered.get() + 1);
                        view! { <Text>{item.1}</Text> }
                    };
                    view! { <List<Item> items={items} keyForItem={key} renderItem={render} /> }.into_node()
                } else {
                    view! {
                        <List<Item> items={items} keyForItem={key} renderItem={move |item: Item| {
                            rendered.set(rendered.get() + 1);
                            view! { <Text>{item.1}</Text> }
                        }} />
                    }
                    .into_node()
                }
            }
        };
        // Each row's id and text.
        let rows = |app: &mut Headless| {
            let document = app.document();
            let column = &document["root"]["children"][0]["children"][0];
            let row = |row: &Value| {
                let mut shown = Vec::new();
                texts(row, &mut shown);
                (row["id"].as_str().unwrap_or_default().to_string(), shown.concat())
            };
            column["children"].as_array().into_iter().flatten().map(row).collect::<Vec<_>>()
        };
        let half = N as usize / 2;
        type Step = (&'static str, fn(&mut Vec<Item>), usize, usize);
        // A change, and the rows it renders with and without the index.
        let steps: [Step; 5] = [
            ("one item changed", |items| items[N as usize / 2].1.push('!'), 1, 1),
            ("one appended", |items| items.push((N, "new".into())), 1, 1),
            ("one removed from the middle (the rows after it move up)", |items| {
                items.remove(N as usize / 2);
            }, half, 0),
            ("reversed", |items| items.reverse(), N as usize, 0),
            ("cleared", |items| items.clear(), 0, 0),
        ];
        let keys = |items: &Vec<Item>| items.iter().map(|item| item.0).collect::<HashSet<u32>>();
        let ids = |rows: &[(String, String)]| rows.iter().map(|(id, _)| id.clone()).collect::<HashSet<String>>();
        let shown = |rows: &[(String, String)]| rows.iter().map(|(_, text)| text.clone()).collect::<Vec<_>>();
        for by_index in [true, false] {
            let rendered = Rc::new(Cell::new(0));
            let items = signal((0..N).map(|id| (id, format!("item {id}"))).collect::<Vec<Item>>());
            let mut app = Headless::new(list(items, rendered.clone(), by_index), None);
            assert_eq!(rendered.replace(0), N as usize);
            let mut before = rows(&mut app);
            for (step, change, with_index, alone) in steps {
                let keys_before = items.with(keys);
                items.update(change);
                app.advance(std::time::Duration::ZERO);
                let renders = if by_index { with_index } else { alone };
                assert_eq!(rendered.replace(0), renders, "{step} (index read: {by_index}): rows rendered");
                let after = rows(&mut app);
                let mut fresh = Headless::new(list(signal(items.get()), Rc::default(), by_index), None);
                assert_eq!(shown(&after), shown(&rows(&mut fresh)), "{step} (index read: {by_index}): as a fresh mount shows");
                let kept = items.with(keys).intersection(&keys_before).count();
                assert_eq!(ids(&before).intersection(&ids(&after)).count(), kept, "{step} (index read: {by_index}): every kept key keeps its row, and only those");
                before = after;
            }
        }
    }

    #[test]
    fn without_items_its_children_go_in_the_column() {
        let mut app = Headless::new(|| view! { <List<()>><Text>"alone"</Text></List> }, None);
        let document = app.document();
        let column = &document["root"]["children"][0]["children"][0];
        assert_eq!(column["children"][0]["text"], "alone");
    }

    #[test]
    fn items_left_out_show_its_children_and_gap_its_default() {
        let given = signal(false);
        let render = |item: String, _| view! { <Text>{item}</Text> };
        let mut app = Headless::new(
            move || {
                let items: Prop<Vec<String>> = Prop::maybe(move || given.get().then(|| vec!["a".to_string()]));
                let gap: Prop<f64> = Prop::maybe(move || given.get().then_some(4.0));
                view! { <List<String> items={items} renderItem={render} gap={gap}><Text>"alone"</Text></List> }
            },
            None,
        );
        let shown = |app: &mut Headless| {
            let document = app.document();
            let column = document["root"]["children"][0]["children"][0].clone();
            let mut out = Vec::new();
            texts(&column, &mut out);
            (out, column["style"]["gap"].clone())
        };
        let default_gap = shown(&mut Headless::new(|| view! { <List<()>><Text>"alone"</Text></List> }, None)).1;
        assert_eq!(shown(&mut app), (vec!["alone".to_string()], default_gap.clone()));
        given.set(true);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(shown(&mut app), (vec!["a".to_string()], Value::from(4)));
        given.set(false);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(shown(&mut app), (vec!["alone".to_string()], default_gap));
    }

    #[test]
    fn its_props_given_signals_follow_them_as_a_fresh_render_shows() {
        let render = |item: String, _| view! { <Text>{item}</Text> };
        let live = signal(false);
        let items = move || if live.get() { vec!["b".to_string(), "c".to_string()] } else { vec!["a".to_string()] };
        let mut app = Headless::new(
            move || {
                view! {
                    <List<String> id="list" items={items} renderItem={render} gap={move || if live.get() { 8.0 } else { 2.0 }}
                        align={move || if live.get() { "center" } else { "start" }.to_string()} padding={move || StyleValue::from(if live.get() { 6.0 } else { 0.0 })} />
                }
            },
            None,
        );
        live.set(true);
        app.advance(std::time::Duration::ZERO);
        let after = app.document()["root"]["children"][0].clone();
        drop(app);
        let mut fixed = Headless::new(
            move || view! { <List<String> id="list" items={vec!["b".to_string(), "c".to_string()]} renderItem={render} gap={8} align="center" padding={6} /> },
            None,
        );
        let fresh = fixed.document()["root"]["children"][0].clone();
        let strip = |mut node: Value| {
            fn blank(value: &mut Value) {
                match value {
                    Value::Object(members) => {
                        members.remove("id");
                        members.values_mut().for_each(blank);
                    }
                    Value::Array(items) => items.iter_mut().for_each(blank),
                    _ => {}
                }
            }
            blank(&mut node);
            node
        };
        let (after, fresh) = (strip(after), strip(fresh));
        if after != fresh {
            let (a, b) = (after.to_string(), fresh.to_string());
            let at = a.bytes().zip(b.bytes()).position(|(x, y)| x != y).unwrap_or(0);
            panic!("differ at {at}: {} / {}", &a[at.saturating_sub(120)..(at + 120).min(a.len())], &b[at.saturating_sub(120)..(at + 120).min(b.len())]);
        }
    }

    #[test]
    #[should_panic(expected = "List with items requires renderItem")]
    fn items_need_a_render() {
        let _app = Headless::new(|| view! { <List items={["x"]} /> }, None);
    }
}
